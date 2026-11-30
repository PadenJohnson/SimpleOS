//! xz decompression (LZMA2 inside the xz container), for encyclopedia (ZIM) files made before
//! 2021, which compress their articles this way. Whole streams in memory, one block after
//! another; the integrity checks are skipped (a damaged article just reads wrongly).

use alloc::vec;
use alloc::vec::Vec;

/// The range decoder.
struct Rc<'a> {
    data: &'a [u8],
    pos: usize,
    range: u32,
    code: u32,
}

impl<'a> Rc<'a> {
    fn new(data: &'a [u8], pos: usize) -> Option<Rc<'a>> {
        let b = data.get(pos..pos + 5)?;
        if b[0] != 0 {
            return None;
        }
        Some(Rc { data, pos: pos + 5, range: 0xFFFF_FFFF, code: u32::from_be_bytes([b[1], b[2], b[3], b[4]]) })
    }
    #[inline]
    fn normalize(&mut self) {
        if self.range < 1 << 24 {
            self.range <<= 8;
            self.code = (self.code << 8) | self.data.get(self.pos).copied().unwrap_or(0) as u32;
            self.pos += 1;
        }
    }
    #[inline]
    fn bit(&mut self, p: &mut u16) -> u32 {
        self.normalize();
        let bound = (self.range >> 11) * *p as u32;
        if self.code < bound {
            self.range = bound;
            *p += (2048 - *p) >> 5;
            0
        } else {
            self.range -= bound;
            self.code -= bound;
            *p -= *p >> 5;
            1
        }
    }
    fn direct(&mut self, n: u32) -> u32 {
        let mut r = 0;
        for _ in 0..n {
            self.normalize();
            self.range >>= 1;
            let b = if self.code >= self.range {
                self.code -= self.range;
                1
            } else {
                0
            };
            r = (r << 1) | b;
        }
        r
    }
    fn tree(&mut self, probs: &mut [u16], bits: u32) -> u32 {
        let mut m = 1usize;
        for _ in 0..bits {
            m = (m << 1) | self.bit(&mut probs[m]) as usize;
        }
        m as u32 - (1 << bits)
    }
    /// A reverse bit tree whose node 1 is `probs[first]`.
    fn tree_rev(&mut self, probs: &mut [u16], first: usize, bits: u32) -> u32 {
        let mut m = 1usize;
        let mut r = 0;
        for i in 0..bits {
            let b = self.bit(&mut probs[first + m - 1]);
            m = (m << 1) | b as usize;
            r |= b << i;
        }
        r
    }
}

struct Len {
    choice: u16,
    choice2: u16,
    low: [[u16; 8]; 16],
    mid: [[u16; 8]; 16],
    high: [u16; 256],
}

impl Len {
    fn new() -> Len {
        Len { choice: 1024, choice2: 1024, low: [[1024; 8]; 16], mid: [[1024; 8]; 16], high: [1024; 256] }
    }
    fn get(&mut self, rc: &mut Rc, ps: usize) -> u32 {
        if rc.bit(&mut self.choice) == 0 {
            rc.tree(&mut self.low[ps], 3) + 2
        } else if rc.bit(&mut self.choice2) == 0 {
            rc.tree(&mut self.mid[ps], 3) + 10
        } else {
            rc.tree(&mut self.high, 8) + 18
        }
    }
}

struct Lzma {
    lc: u32,
    lp: u32,
    pb: u32,
    literal: Vec<u16>,
    is_match: [u16; 192],
    is_rep: [u16; 12],
    is_rep0: [u16; 12],
    is_rep1: [u16; 12],
    is_rep2: [u16; 12],
    is_rep0_long: [u16; 192],
    slot: [[u16; 64]; 4],
    special: [u16; 114],
    align: [u16; 16],
    len: Len,
    rep_len: Len,
    state: usize,
    reps: [u32; 4],
}

impl Lzma {
    fn new(props: u8) -> Option<Lzma> {
        let d = props as u32;
        if d >= 9 * 5 * 5 {
            return None;
        }
        let (lc, lp, pb) = (d % 9, (d / 9) % 5, d / 45);
        if lc + lp > 4 {
            return None;
        }
        Some(Lzma {
            lc,
            lp,
            pb,
            literal: vec![1024; 0x300 << (lc + lp)],
            is_match: [1024; 192],
            is_rep: [1024; 12],
            is_rep0: [1024; 12],
            is_rep1: [1024; 12],
            is_rep2: [1024; 12],
            is_rep0_long: [1024; 192],
            slot: [[1024; 64]; 4],
            special: [1024; 114],
            align: [1024; 16],
            len: Len::new(),
            rep_len: Len::new(),
            state: 0,
            reps: [0; 4],
        })
    }

    fn reset(&mut self) {
        let props = (self.pb * 5 + self.lp) * 9 + self.lc;
        *self = Lzma::new(props as u8).unwrap();
    }

    /// Decode until `out` is `end` long. `base` is where the dictionary starts in `out`.
    fn run(&mut self, rc: &mut Rc, out: &mut Vec<u8>, base: usize, end: usize) -> Option<()> {
        let pb_mask = (1usize << self.pb) - 1;
        let lp_mask = (1usize << self.lp) - 1;
        while out.len() < end {
            let pos = out.len() - base;
            let ps = pos & pb_mask;
            let st = self.state;
            if rc.bit(&mut self.is_match[(st << 4) | ps]) == 0 {
                // A literal byte.
                let prev = if pos > 0 { out[out.len() - 1] as usize } else { 0 };
                let ls = ((pos & lp_mask) << self.lc) + (prev >> (8 - self.lc));
                let probs = &mut self.literal[0x300 * ls..0x300 * (ls + 1)];
                let mut sym = 1usize;
                if st < 7 {
                    while sym < 0x100 {
                        sym = (sym << 1) | rc.bit(&mut probs[sym]) as usize;
                    }
                } else {
                    let d = self.reps[0] as usize + 1;
                    if d > pos {
                        return None;
                    }
                    let mut match_byte = (out[out.len() - d] as usize) << 1;
                    let mut offset = 0x100usize;
                    while sym < 0x100 {
                        let match_bit = match_byte & offset;
                        match_byte <<= 1;
                        let i = offset + match_bit + sym;
                        if rc.bit(&mut probs[i]) == 1 {
                            sym = (sym << 1) | 1;
                            offset = match_bit;
                        } else {
                            sym <<= 1;
                            offset ^= match_bit;
                        }
                    }
                }
                out.push(sym as u8);
                self.state = if st < 4 { 0 } else if st < 10 { st - 3 } else { st - 6 };
                continue;
            }
            let len;
            if rc.bit(&mut self.is_rep[st]) == 0 {
                // A new match.
                self.reps[3] = self.reps[2];
                self.reps[2] = self.reps[1];
                self.reps[1] = self.reps[0];
                len = self.len.get(rc, ps);
                self.state = if st < 7 { 7 } else { 10 };
                let ls = (len as usize - 2).min(3);
                let slot = rc.tree(&mut self.slot[ls], 6);
                let dist = if slot < 4 {
                    slot
                } else {
                    let direct = (slot >> 1) - 1;
                    let mut d = (2 | (slot & 1)) << direct;
                    if slot < 14 {
                        d += rc.tree_rev(&mut self.special, (d - slot) as usize, direct);
                    } else {
                        d += rc.direct(direct - 4) << 4;
                        d += rc.tree_rev(&mut self.align, 1, 4);
                    }
                    d
                };
                if dist == 0xFFFF_FFFF {
                    return None; // an end marker: LZMA2 doesn't use them
                }
                self.reps[0] = dist;
            } else {
                if rc.bit(&mut self.is_rep0[st]) == 0 {
                    if rc.bit(&mut self.is_rep0_long[(st << 4) | ps]) == 0 {
                        // One byte from the last distance.
                        self.state = if st < 7 { 9 } else { 11 };
                        let d = self.reps[0] as usize + 1;
                        if d > pos {
                            return None;
                        }
                        out.push(out[out.len() - d]);
                        continue;
                    }
                } else {
                    let d;
                    if rc.bit(&mut self.is_rep1[st]) == 0 {
                        d = self.reps[1];
                    } else {
                        if rc.bit(&mut self.is_rep2[st]) == 0 {
                            d = self.reps[2];
                        } else {
                            d = self.reps[3];
                            self.reps[3] = self.reps[2];
                        }
                        self.reps[2] = self.reps[1];
                    }
                    self.reps[1] = self.reps[0];
                    self.reps[0] = d;
                }
                len = self.rep_len.get(rc, ps);
                self.state = if st < 7 { 8 } else { 11 };
            }
            let d = self.reps[0] as usize + 1;
            if d > pos {
                return None;
            }
            let n = (len as usize).min(end - out.len());
            let from = out.len() - d;
            for k in 0..n {
                let b = out[from + k];
                out.push(b);
            }
        }
        Some(())
    }
}

fn be16(d: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_be_bytes([*d.get(p)?, *d.get(p + 1)?]) as usize)
}

/// Raw LZMA2 data from `pos`: appended to `out`; returns where it ended.
fn lzma2(data: &[u8], mut pos: usize, out: &mut Vec<u8>) -> Option<usize> {
    let mut lz: Option<Lzma> = None;
    let mut base = out.len();
    loop {
        let c = *data.get(pos)?;
        pos += 1;
        if c == 0 {
            return Some(pos);
        }
        if c == 1 || c == 2 {
            // Stored as is.
            if c == 1 {
                base = out.len();
            }
            let n = be16(data, pos)? + 1;
            out.extend_from_slice(data.get(pos + 2..pos + 2 + n)?);
            pos += 2 + n;
            continue;
        }
        if c < 0x80 {
            return None;
        }
        let unpacked = (((c & 0x1F) as usize) << 16) + be16(data, pos)? + 1;
        let packed = be16(data, pos + 2)? + 1;
        pos += 4;
        let mode = (c >> 5) & 3;
        if mode == 3 {
            base = out.len();
        }
        if mode >= 2 {
            lz = Some(Lzma::new(*data.get(pos)?)?);
            pos += 1;
        } else if mode == 1 {
            lz.as_mut()?.reset();
        }
        let l = lz.as_mut()?;
        let chunk = data.get(pos..pos + packed)?;
        let mut rc = Rc::new(chunk, 0)?;
        let end = out.len() + unpacked;
        l.run(&mut rc, out, base, end)?;
        pos += packed;
    }
}

fn varint(d: &[u8], p: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for i in 0..9 {
        let b = *d.get(*p)?;
        *p += 1;
        v |= ((b & 0x7F) as u64) << (7 * i);
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Decompress an xz stream (`size_hint`: roughly how big it will be, for the first allocation).
pub fn decompress(data: &[u8], size_hint: usize) -> Option<Vec<u8>> {
    if data.get(..6)? != [0xFD, b'7', b'z', b'X', b'Z', 0] {
        return None;
    }
    const CHECK: [usize; 16] = [0, 4, 4, 4, 8, 8, 8, 16, 16, 16, 32, 32, 32, 64, 64, 64];
    let check = CHECK[(*data.get(7)? & 15) as usize];
    let mut out = Vec::with_capacity(size_hint);
    let mut pos = 12;
    loop {
        let hs = *data.get(pos)?;
        if hs == 0 {
            break; // the index: no more blocks
        }
        let start = pos;
        let hlen = (hs as usize + 1) * 4;
        let flags = *data.get(pos + 1)?;
        let mut p = pos + 2;
        if flags & 0x40 != 0 {
            varint(data, &mut p)?;
        }
        if flags & 0x80 != 0 {
            varint(data, &mut p)?;
        }
        // One filter, LZMA2 (others, such as the x86 code filter, don't appear in ZIM files).
        if flags & 3 != 0 || varint(data, &mut p)? != 0x21 {
            return None;
        }
        pos = start + hlen;
        pos = lzma2(data, pos, &mut out)?;
        pos = (pos + 3) & !3;
        pos += check;
    }
    Some(out)
}
