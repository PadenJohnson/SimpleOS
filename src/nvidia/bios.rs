//! The card's VBIOS: the tables the display driver needs and an interpreter for the small
//! scripts the card keeps for switching outputs on and training DisplayPort links.
//!
//! Ported from nouveau (MIT licence): nvkm/subdev/bios/bit.c, dcb.c, conn.c, dp.c, disp.c,
//! pll.c and init.c. Only what the display engine uses is here; an unknown script opcode stops
//! the script with an error rather than guessing.

use super::Bar0;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub struct Bios<'a> {
    pub b: &'a [u8],
}

/// A display output path from the DCB (nouveau struct dcb_output).
#[derive(Clone, Copy, Debug)]
pub struct DcbOut {
    pub index: u8,
    /// 0 analog, 1 TV, 2 TMDS, 3 LVDS, 6 DisplayPort.
    pub ty: u8,
    /// Output resources it may use (a bit per SOR; the lowest is its pad macro).
    pub or: u8,
    pub location: u8,
    pub connector: u8,
    pub heads: u8,
    /// Its I2C/AUX table entry.
    pub i2c_index: u8,
    /// Sub-links (pad links) it uses: 1 = A, 2 = B, 3 = both.
    pub link: u8,
    /// DisplayPort: the most the board supports (link rate in 0.27 Gbit/s units, lanes).
    pub dp_bw: u8,
    pub dp_nr: u8,
    pub hasht: u16,
    pub hashm: u16,
}

/// DisplayPort output data from the DP table (nouveau struct nvbios_dpout).
#[derive(Clone, Copy, Debug)]
pub struct DpOut {
    pub addr: u32,
    pub flags: u8,
    /// [0] before link training (on Ampere: a table of scripts by link rate), [1] after link
    /// training, [2] spread spectrum on, [3] spread spectrum off, [4] disable the link.
    pub script: [u16; 5],
    /// Scripts by link rate, run before training.
    pub lnkcmp: u16,
}

/// Output script data from the display table (nouveau struct nvbios_outp / nvbios_ocfg).
#[derive(Clone, Copy, Debug)]
pub struct Outp {
    pub addr: u32,
    /// The output-off scripts (for a head that was showing something; unused so far).
    #[allow(dead_code)]
    pub script: [u16; 3],
    sub: u8,
    count: u8,
}

/// PLL limits (nouveau struct nvbios_pll), in kHz.
#[derive(Clone, Copy, Debug)]
pub struct Pll {
    pub refclk: u32,
    #[allow(dead_code)] // logged
    pub vco_min: u32,
    pub vco_max: u32,
    pub in_min: u32,
    pub in_max: u32,
    pub m_min: u32,
    pub m_max: u32,
    pub n_min: u32,
    pub n_max: u32,
    pub p_min: u32,
    pub p_max: u32,
    /// The PLL's registers (table version 0x40; 0 in version 0x50, where they're known).
    pub reg: u32,
}

impl<'a> Bios<'a> {
    pub fn rd8(&self, o: u32) -> u8 {
        self.b.get(o as usize).copied().unwrap_or(0)
    }
    pub fn rd16(&self, o: u32) -> u16 {
        u16::from_le_bytes([self.rd8(o), self.rd8(o + 1)])
    }
    pub fn rd32(&self, o: u32) -> u32 {
        u32::from_le_bytes([self.rd8(o), self.rd8(o + 1), self.rd8(o + 2), self.rd8(o + 3)])
    }

    /// A BIT directory entry: (version, length, offset) (nouveau bios/bit.c).
    pub fn bit(&self, id: u8) -> Option<(u8, u16, u32)> {
        let at = self.b.windows(5).position(|w| w == b"\xff\xb8BIT")? as u32;
        let (count, size) = (self.rd8(at + 10) as u32, self.rd8(at + 9) as u32);
        (0..count).map(|k| at + 12 + k * size).find(|&e| self.rd8(e) == id).map(|e| (self.rd8(e + 1), self.rd16(e + 2), self.rd16(e + 4) as u32))
    }

    /// The DCB's output entries, unused ones skipped (nouveau dcb_outp_parse).
    pub fn dcb_outputs(&self) -> Vec<DcbOut> {
        let mut out = Vec::new();
        let dcb = self.rd16(0x36) as u32;
        let ver = self.rd8(dcb);
        if dcb == 0 || ver < 0x40 {
            return out;
        }
        let (hdr, cnt, len) = (self.rd8(dcb + 1) as u32, self.rd8(dcb + 2) as u32, self.rd8(dcb + 3) as u32);
        for idx in 0..cnt {
            let e = dcb + hdr + idx * len;
            let conn = self.rd32(e);
            if conn == 0 || conn == 0xffff_ffff {
                break;
            }
            let ty = (conn & 0xf) as u8;
            if ty == 0xe {
                break;
            }
            if ty == 0xf {
                continue;
            }
            let conf = self.rd32(e + 4);
            let mut o = DcbOut {
                index: idx as u8,
                ty,
                or: ((conn >> 24) & 0xf) as u8,
                location: ((conn >> 20) & 3) as u8,
                connector: ((conn >> 12) & 0xf) as u8,
                heads: ((conn >> 8) & 0xf) as u8,
                i2c_index: ((conn >> 4) & 0xf) as u8,
                link: 0,
                dp_bw: 0,
                dp_nr: 0,
                hasht: 0,
                hashm: 0,
            };
            if ty == 6 {
                o.dp_bw = match conf & 0x00e0_0000 {
                    0x0000_0000 => 0x06,
                    0x0020_0000 => 0x0a,
                    0x0040_0000 => 0x14,
                    _ => 0x1e,
                };
                o.dp_nr = match (conf >> 24) & 0xf {
                    0xf | 0x4 => 4,
                    0x3 | 0x2 => 2,
                    _ => 1,
                };
            }
            if matches!(ty, 2 | 3 | 6) {
                o.link = ((conf >> 4) & 3) as u8;
            }
            // extdev is 0 for on-chip outputs (location 0), the only kind used here.
            o.hasht = (o.location as u16) << 4 | ty as u16;
            o.hashm = (o.heads as u16) << 8 | (o.link as u16) << 6 | o.or as u16;
            out.push(o);
        }
        out
    }

    /// The DisplayPort AUX channel of an I2C/AUX table entry (nouveau bios/i2c.c, version 4.1:
    /// bits 5-9; 0x1f = none).
    pub fn aux_channel(&self, i2c_index: u8) -> Option<u8> {
        let dcb = self.rd16(0x36) as u32;
        let it = self.rd16(dcb + 4) as u32;
        if dcb == 0 || it == 0 || self.rd8(it) < 0x41 {
            return None;
        }
        let (ih, ic, il) = (self.rd8(it + 1) as u32, self.rd8(it + 2) as u32, self.rd8(it + 3) as u32);
        if i2c_index as u32 >= ic {
            return None;
        }
        let ch = ((self.rd16(it + ih + i2c_index as u32 * il) >> 5) & 0x1f) as u8;
        (ch != 0x1f).then_some(ch)
    }

    /// The I2C port of an I2C/AUX table entry, and the pad it shares with a DisplayPort AUX
    /// channel if it does (nouveau dcb_i2c_parse: version 4.1 packs both in 10 bits; before
    /// that the entry's fourth byte says what kind it is, 5 being a port driven bit by bit).
    pub fn i2c_port(&self, i2c_index: u8) -> Option<(u8, Option<u8>)> {
        let dcb = self.rd16(0x36) as u32;
        let it = self.rd16(dcb + 4) as u32;
        if dcb == 0 || it == 0 {
            return None;
        }
        let ver = self.rd8(it);
        let (ih, ic, il) = (self.rd8(it + 1) as u32, self.rd8(it + 2) as u32, self.rd8(it + 3) as u32);
        if ver < 0x30 || i2c_index as u32 >= ic {
            return None;
        }
        let e = it + ih + i2c_index as u32 * il;
        if ver >= 0x41 {
            let v = self.rd16(e);
            let (drive, aux) = ((v & 0x1f) as u8, ((v >> 5) & 0x1f) as u8);
            return (drive != 0x1f).then_some((drive, (aux != 0x1f).then_some(aux)));
        }
        if self.rd8(e + 3) != 5 {
            return None;
        }
        let share = self.rd8(e + 1);
        Some((self.rd8(e) & 0x0f, (share & 1 != 0).then_some(share >> 1)))
    }

    /// The connector table's type for connector `idx` (nouveau nvbios_connEp): 0x46
    /// DisplayPort, 0x47 eDP, 0x61 HDMI...
    pub fn conn_type(&self, idx: u8) -> u8 {
        let dcb = self.rd16(0x36) as u32;
        if dcb == 0 || self.rd8(dcb + 1) < 0x16 {
            return 0xff;
        }
        let c = self.rd16(dcb + 0x14) as u32;
        if c == 0 || !matches!(self.rd8(c), 0x30 | 0x40) {
            return 0xff;
        }
        let (hdr, cnt, len) = (self.rd8(c + 1) as u32, self.rd8(c + 2) as u32, self.rd8(c + 3) as u32);
        if idx as u32 >= cnt {
            return 0xff;
        }
        self.rd8(c + hdr + idx as u32 * len)
    }

    /// The DP table: (address, version, header, count, entry length) (nouveau nvbios_dp_table).
    fn dp_table(&self) -> Option<(u32, u8, u32, u32, u32)> {
        let (v, l, off) = self.bit(b'd')?;
        if v != 1 || l < 2 {
            return None;
        }
        let data = self.rd16(off) as u32;
        let ver = self.rd8(data);
        if data == 0 || !matches!(ver, 0x40..=0x42) {
            return None;
        }
        Some((data, ver, self.rd8(data + 1) as u32, self.rd8(data + 3) as u32, self.rd8(data + 2) as u32))
    }

    /// The DP table entry for an output (nouveau nvbios_dpout_match, versions 4.x).
    pub fn dpout_match(&self, hasht: u16, hashm: u16) -> Option<DpOut> {
        let (dp, _ver, hdr, cnt, len) = self.dp_table()?;
        for idx in 0..cnt {
            let o = self.rd16(dp + hdr + idx * len) as u32;
            if o == 0 {
                continue;
            }
            let (ty, mask) = (self.rd16(o), self.rd16(o + 2));
            if ty == hasht && mask & hashm == hashm {
                return Some(DpOut {
                    addr: o,
                    flags: self.rd8(o + 4),
                    script: [self.rd16(o + 5), self.rd16(o + 7), self.rd16(o + 0x0b), self.rd16(o + 0x0d), self.rd16(o + 0x0f)],
                    lnkcmp: self.rd16(o + 9),
                });
            }
        }
        None
    }

    /// The DisplayPort table's version (0x40-0x42).
    pub fn dp_version(&self) -> u8 {
        self.dp_table().map(|t| t.1).unwrap_or(0)
    }

    /// Whether the DP table says the board can do multi-stream (nouveau nvkm_dp_new).
    #[allow(dead_code)]
    pub fn dp_mst(&self) -> bool {
        self.dp_table().map(|(d, v, ..)| v >= 0x40 && self.rd8(d + 8) & 4 != 0).unwrap_or(false)
    }

    /// Drive settings for a lane: (post-cursor2, drive current, pre-emphasis, TX power-up)
    /// for the requested post-cursor2, voltage swing and pre-emphasis levels (nouveau
    /// nvbios_dpcfg_match, versions 4.x).
    pub fn dpcfg_match(&self, dpout: &DpOut, pc: u8, vs: u8, pe: u8) -> Option<(u8, u8, u8, u8)> {
        let (dp, ver, hdr, cnt, len) = self.dp_table()?;
        const VSOFF: [u32; 4] = [0, 4, 7, 9];
        let mut idx = pc as u32 * 10 + VSOFF[(vs & 3) as usize] + pe as u32;
        let out_hdr = self.rd8(dp + 4) as u32;
        if (0x40..=0x41).contains(&ver) && out_hdr >= 0x12 {
            idx += self.rd8(dpout.addr + 0x11) as u32 * 40;
        } else if ver >= 0x42 {
            idx += self.rd8(dpout.addr + 0x11) as u32 * 10;
        }
        let cfg_hdr = hdr + len * cnt;
        let cfg_len = self.rd8(dp + 6) as u32;
        let cfg_cnt = self.rd8(dp + 7) as u32 * self.rd8(dp + 5) as u32;
        if idx >= cfg_cnt {
            return None;
        }
        let d = dp + cfg_hdr + idx * cfg_len;
        Some(if ver >= 0x42 {
            (0, self.rd8(d), self.rd8(d + 1), self.rd8(d + 2))
        } else {
            (self.rd8(d), self.rd8(d + 1), self.rd8(d + 2), self.rd8(d + 3))
        })
    }

    /// The display table entry for an output (nouveau nvbios_outp_match).
    pub fn outp_match(&self, ty: u16, mask: u16) -> Option<Outp> {
        let (v, _, off) = self.bit(b'U')?;
        if v != 1 {
            return None;
        }
        let dt = self.rd16(off) as u32;
        let ver = self.rd8(dt);
        if dt == 0 || !matches!(ver, 0x20..=0x22) {
            return None;
        }
        let (hdr, len, cnt, sub) = (self.rd8(dt + 1) as u32, self.rd8(dt + 2) as u32, self.rd8(dt + 3) as u32, self.rd8(dt + 4));
        if len < 2 || sub < 0x0a {
            return None;
        }
        for idx in 0..cnt {
            let data = self.rd16(dt + hdr + idx * len) as u32;
            if data == 0 {
                continue;
            }
            let t = self.rd16(data);
            let mut m = self.rd32(data + 2);
            if ver <= 0x20 {
                m |= 0xc0;
            }
            if t == ty && m & mask as u32 == mask as u32 {
                return Some(Outp {
                    addr: data,
                    script: [self.rd16(data + 6), self.rd16(data + 8), if sub >= 0x0c { self.rd16(data + 0x0a) } else { 0 }],
                    sub,
                    count: self.rd8(data + 5),
                });
            }
        }
        None
    }

    /// The output's clock-compare tables for a protocol and flags (nouveau nvbios_ocfg_match).
    pub fn ocfg_match(&self, o: &Outp, proto: u8, flags: u8) -> Option<[u16; 2]> {
        (0..o.count as u32).map(|k| o.addr + o.sub as u32 + k * 6).find_map(|d| {
            let (p, f) = (self.rd8(d), self.rd8(d + 1));
            ((p == proto || p == 0xff) && f == flags).then(|| [self.rd16(d + 2), self.rd16(d + 4)])
        })
    }

    /// The script for a pixel clock from a clock-compare table (nouveau nvbios_oclk_match).
    pub fn oclk_match(&self, mut cmp: u16, khz: u32) -> u16 {
        for _ in 0..64 {
            if cmp == 0 {
                break;
            }
            if khz / 10 >= self.rd16(cmp as u32) as u32 {
                return self.rd16(cmp as u32 + 2);
            }
            cmp += 4;
        }
        0
    }

    /// PLL limits for a PLL type (0x80 + head for the pixel clocks), from the table BIT 'C'
    /// points at (nouveau nvbios_pll_parse): version 0x50 (Volta and newer), or 0x40 (Fermi:
    /// the limits in a block of their own, with the PLL's registers).
    pub fn pll(&self, ty: u8) -> Option<Pll> {
        let (v, l, off) = self.bit(b'C')?;
        let data = match v {
            1 if l >= 10 => self.rd16(off + 8) as u32,
            2 if l >= 4 => self.rd32(off),
            _ => 0,
        };
        let ver = if data == 0 { 0 } else { self.rd8(data) };
        if ver != 0x50 && ver != 0x40 {
            return None;
        }
        let (hdr, len, cnt) = (self.rd8(data + 1) as u32, self.rd8(data + 2) as u32, self.rd8(data + 3) as u32);
        let d = (0..cnt).map(|k| data + hdr + k * len).find(|&d| self.rd8(d) == ty)?;
        if ver == 0x40 {
            let lim = self.rd16(d + 1) as u32;
            return Some(Pll {
                refclk: self.rd16(d + 9) as u32 * 1000,
                vco_min: self.rd16(lim) as u32 * 1000,
                vco_max: self.rd16(lim + 2) as u32 * 1000,
                in_min: self.rd16(lim + 4) as u32 * 1000,
                in_max: self.rd16(lim + 6) as u32 * 1000,
                m_min: self.rd8(lim + 8) as u32,
                m_max: self.rd8(lim + 9) as u32,
                n_min: self.rd8(lim + 10) as u32,
                n_max: self.rd8(lim + 11) as u32,
                p_min: self.rd8(lim + 12) as u32,
                p_max: self.rd8(lim + 13) as u32,
                reg: self.rd32(d + 3),
            });
        }
        Some(Pll {
            reg: 0,
            refclk: self.rd16(d + 1) as u32 * 1000,
            vco_min: self.rd16(d + 5) as u32 * 1000,
            vco_max: self.rd16(d + 7) as u32 * 1000,
            in_min: self.rd16(d + 9) as u32 * 1000,
            in_max: self.rd16(d + 11) as u32 * 1000,
            m_min: self.rd8(d + 13) as u32,
            m_max: self.rd8(d + 14) as u32,
            n_min: self.rd8(d + 15) as u32,
            n_max: self.rd8(d + 16) as u32,
            p_min: self.rd8(d + 17) as u32,
            p_max: self.rd8(d + 18) as u32,
        })
    }

    /// The init tables' pointers (BIT 'I'): 0 scripts, 2 macro index, 4 macros, 6 conditions,
    /// 8 I/O conditions, 0x10 translation tables (nouveau init_table_).
    fn init_table(&self, offset: u32) -> u32 {
        match self.bit(b'I') {
            Some((_, len, off)) if len as u32 >= offset + 2 => self.rd16(off + offset) as u32,
            _ => 0,
        }
    }
}

/// PLL coefficients for a frequency in kHz: (N, fN, M, P) (nouveau gt215_pll_calc, with the
/// fractional part).
pub fn pll_calc(info: &Pll, freq: u32) -> Option<(u32, u32, u32, u32)> {
    let mut p = info.vco_max / freq.max(1);
    if p > info.p_max {
        p = info.p_max;
    }
    if p < info.p_min {
        p = info.p_min;
    }
    if p == 0 {
        p = 1;
    }
    let refclk = info.refclk.max(1);
    let lm = ((refclk + info.in_max) / info.in_max.max(1)).max(info.m_min);
    let hm = ((refclk + info.in_min) / info.in_min.max(1)).min(info.m_max);
    let lm = lm.min(hm);
    for m in lm..=hm {
        let tmp = freq as u64 * p as u64 * m as u64;
        let mut n = (tmp / refclk as u64) as u32;
        let rem = (tmp % refclk as u64) as u32;
        if rem < refclk / 2 {
            n = n.wrapping_sub(1);
        }
        let fnum = tmp as i64 - n as i64 * refclk as i64;
        if n < info.n_min {
            continue;
        }
        if n > info.n_max {
            break;
        }
        let fn_ = ((((fnum as u64) << 13) + refclk as u64 / 2) / refclk as u64) as u32;
        return Some((n, fn_.wrapping_sub(4096) & 0xffff, m, p));
    }
    None
}

/// Running one script: the output it's for and what it may touch (nouveau struct nvbios_init).
pub struct Init<'a, 'b> {
    pub r: &'a Bar0,
    pub bios: &'a Bios<'b>,
    pub outp: Option<DcbOut>,
    /// The output's AUX channel and connector type (for AUX opcodes and conditions).
    pub aux: Option<u8>,
    pub conn_type: u8,
    pub or: i32,
    pub link: i32,
    pub head: i32,
    /// Log every register and AUX write.
    pub trace: bool,
    execute: u8,
    nested: u32,
    steps: u32,
    pub writes: u32,
    /// Where a repeated stretch starts and ends (INIT_REPEAT).
    repeat: u32,
    repend: u32,
    /// The memory configuration the board's straps pick, once read.
    ramcfg: Option<u8>,
    /// The chip's GPIO lines are the GeForce 8 to Fermi kind (INIT_GPIO can set them).
    pub gpio_nv50: bool,
    /// Things a script asked for that aren't done (clocks other than the pixel clocks, as
    /// in nouveau; I2C devices).
    pub skipped: u32,
}

impl<'a, 'b> Init<'a, 'b> {
    pub fn new(r: &'a Bar0, bios: &'a Bios<'b>, outp: Option<DcbOut>, aux: Option<u8>, or: i32, link: i32, head: i32) -> Self {
        let conn_type = outp.map(|o| bios.conn_type(o.connector)).unwrap_or(0xff);
        Init { r, bios, outp, aux, conn_type, or, link, head, trace: true, execute: 1, nested: 0, steps: 0, writes: 0, repeat: 0, repend: 0, ramcfg: None, gpio_nv50: false, skipped: 0 }
    }

    /// Run the script at `addr` without logging each write; `execute` false only walks
    /// through it (every opcode must be known and the script must end).
    pub fn run_quiet(&mut self, addr: u32, execute: bool) -> Result<(), String> {
        if addr == 0 {
            return Ok(());
        }
        self.trace = false;
        self.execute = execute as u8;
        self.nested = 0;
        self.steps = 0;
        self.repeat = 0;
        self.exec(addr)
    }

    /// The start-up scripts, in order (nouveau nvbios_post): the script table's, then the
    /// one more the table of tables lists.
    pub fn post_scripts(&self) -> Vec<u32> {
        let mut out = Vec::new();
        for k in 0..64u8 {
            match self.script_table(k) {
                0 => break,
                s => out.push(s),
            }
        }
        let extra = self.bios.init_table(14);
        if extra != 0 {
            out.push(extra);
        }
        out
    }

    /// Every GPIO line to its starting state (what nouveau does once the scripts have run).
    pub fn gpio_defaults(&mut self) -> Result<(), String> {
        self.execute = 1;
        self.gpio_reset(&[])
    }

    fn force(&mut self, on: bool) {
        if on {
            self.execute |= 0x04;
        } else {
            self.execute &= !0x04;
        }
    }

    /// A VGA I/O port (mirrored at BAR0 0x601000 from GeForce 8 on).
    fn rdport(&self, port: u16) -> u8 {
        if self.exec_on() { self.r.rd8(0x601000 + port as u32) } else { 0 }
    }
    fn wrport(&mut self, port: u16, value: u8) {
        if self.exec_on() {
            self.r.wr8(0x601000 + port as u32, value);
            self.writes += 1;
        }
    }

    fn io_condition_met(&self, cond: u8) -> bool {
        let t = self.bios.init_table(8);
        if t == 0 {
            return false;
        }
        let e = t + cond as u32 * 5;
        let b = self.bios;
        self.rdvgai(b.rd16(e), b.rd8(e + 2)) & b.rd8(e + 3) == b.rd8(e + 4)
    }

    fn io_flag_condition_met(&self, cond: u8) -> bool {
        let t = self.bios.init_table(10);
        if t == 0 {
            return false;
        }
        let e = t + cond as u32 * 9;
        let b = self.bios;
        let ioval = (self.rdvgai(b.rd16(e), b.rd8(e + 2)) & b.rd8(e + 3)) >> (b.rd8(e + 4) & 7);
        b.rd8(b.rd16(e + 5) as u32 + ioval as u32) & b.rd8(e + 7) == b.rd8(e + 8)
    }

    /// A clock a script wants set. nouveau sets only the pixel clocks from here on these
    /// chips, and those are set when a monitor is lit; so this only counts.
    fn prog_pll(&mut self, id: u32, khz: u32) {
        if self.exec_on() {
            if self.trace {
                kprintln!("nvidia:       clock {:#x} to {} kHz: not set", id, khz);
            }
            self.skipped += 1;
        }
    }

    /// How many memory configurations the VBIOS has data for (nouveau nvbios_ramcfg_count).
    fn ramcfg_count(&self) -> u32 {
        match self.bios.bit(b'M') {
            Some((1, len, off)) if len >= 5 => self.bios.rd8(off + 2) as u32,
            Some((2, len, off)) if len >= 3 => self.bios.rd8(off) as u32,
            _ => 0,
        }
    }

    /// Which of them this board's straps pick (nouveau nvbios_ramcfg_index; read once, as
    /// reading the straps again upsets the memory controller on these chips).
    fn ramcfg_index(&mut self) -> u32 {
        if let Some(v) = self.ramcfg {
            return v as u32;
        }
        let b = self.bios;
        let mut strap = if self.exec_on() { ((self.r.rd(0x101000) & 0x3c) >> 2) as u8 } else { 0 };
        let mut xlat = 0u32;
        let mut group = None;
        match b.bit(b'M') {
            Some((1, len, off)) if len >= 5 => xlat = b.rd16(off + 3) as u32,
            Some((2, len, off)) if len >= 3 => {
                // The table that maps straps to groups (M0203), where there is one.
                let t = if len >= 7 { b.rd16(off + 3) as u32 } else { 0 };
                if t != 0 && b.rd8(t) == 0x10 {
                    let (hdr, elen, cnt) = (b.rd8(t + 1) as u32, b.rd8(t + 2) as u32, b.rd8(t + 3) as u32);
                    if b.rd8(t + 4) == 0 {
                        group = (0..cnt).map(|k| t + hdr + k * elen).find(|&e| b.rd8(e) >> 4 == strap).map(|e| b.rd8(e + 1) & 0x0f);
                    }
                }
                if group.is_none() {
                    xlat = b.rd16(off + 1) as u32;
                }
            }
            _ => {}
        }
        if let Some(g) = group {
            strap = g;
        } else if xlat != 0 {
            strap = b.rd8(xlat + strap as u32);
        }
        if self.exec_on() {
            self.ramcfg = Some(strap);
        }
        strap as u32
    }

    /// The board's GPIO lines to what the VBIOS says they start as: every function, or all
    /// but those in `except` (nouveau nv50_gpio_reset).
    fn gpio_reset(&mut self, except: &[u8]) -> Result<(), String> {
        if !self.exec_on() {
            return Ok(());
        }
        if !self.gpio_nv50 {
            self.skipped += 1;
            return Ok(());
        }
        let b = self.bios;
        let dcb = b.rd16(0x36) as u32;
        let g = if dcb != 0 && b.rd8(dcb + 1) >= 0x0c { b.rd16(dcb + 0x0a) as u32 } else { 0 };
        if g == 0 || !(0x40..0x41).contains(&b.rd8(g)) {
            return Ok(());
        }
        let (hdr, cnt, len) = (b.rd8(g + 1) as u32, b.rd8(g + 2) as u32, b.rd8(g + 3) as u32);
        for k in 0..cnt {
            let data = b.rd32(g + hdr + k * len);
            let (line, func) = (data & 0x1f, ((data >> 8) & 0xff) as u8);
            if func == 0xff || except.contains(&func) {
                continue;
            }
            // Its default state's direction and level.
            let defs = (data >> 24) & 1;
            let log = (data >> (27 + defs * 2)) & 3;
            let (dir, out) = ((log >> 1) & 1, log & 1);
            let shift = (line & 7) * 4;
            self.mask([0xe104u32, 0xe108, 0xe280, 0xe284][(line >> 3) as usize], 3 << shift, ((dir ^ 1) << 1 | out) << shift)?;
            let (unk0, unk1) = ((data >> 25) & 1, (data >> 26) & 1);
            let lsh = line & 0xf;
            self.mask([0xe100u32, 0xe28c][(line >> 4) as usize], 0x0001_0001 << lsh, (unk1 << 16 | unk0) << lsh)?;
        }
        Ok(())
    }

    /// Where an old-style TMDS opcode's registers are (nouveau init_tmds_reg).
    fn tmds_reg(&self, tmds: u8) -> u32 {
        const OFFSET: [u32; 13] = [0, 0, 0x8, 0, 0x2000, 0, 0, 0, 0x2008, 0, 0, 0, 0x2000];
        if tmds >= 0x80 {
            match self.outp {
                Some(o) => 0x6808b0 + (OFFSET.get(o.or as usize).copied().unwrap_or(0) ^ if tmds == 0x81 { 8 } else { 0 }),
                None => 0,
            }
        } else {
            [0x6808b0u32, 0x6808b8, 0x6828b0, 0x6828b8].get(tmds as usize).copied().unwrap_or(0)
        }
    }

    /// Run the script at `addr` (nouveau nvbios_init / nvbios_exec).
    pub fn run(&mut self, addr: u16, what: &str) -> Result<(), String> {
        if addr == 0 {
            return Ok(());
        }
        kprintln!("nvidia:     script {:#06x} ({}), output {}, link {}, head {}", addr, what, self.or, self.link, self.head);
        self.execute = 1;
        self.nested = 0;
        self.steps = 0;
        let r = self.exec(addr as u32);
        if let Err(e) = &r {
            kprintln!("nvidia:     script {:#06x} stopped: {}", addr, e);
        }
        r
    }

    fn exec_on(&self) -> bool {
        self.execute == 1 || self.execute & 5 == 5
    }
    fn exec_set(&mut self, on: bool) {
        if on {
            self.execute &= 0xfd;
        } else {
            self.execute |= 0x02;
        }
    }

    /// A script's register address, with the display bits applied (nouveau init_nvreg):
    /// 0x80000000 adds the head's offset, 0x40000000 the output's, 0x20000000 its sub-link's.
    fn nvreg(&self, mut reg: u32) -> Result<u32, String> {
        reg &= !3;
        if reg & 0x8000_0000 != 0 {
            if self.exec_on() && self.head < 0 {
                return Err(String::from("script needs a head"));
            }
            reg = (reg & !0x8000_0000).wrapping_add(self.head.max(0) as u32 * 0x800);
        }
        if reg & 0x4000_0000 != 0 {
            if self.exec_on() && self.or < 0 {
                return Err(String::from("script needs an output"));
            }
            reg = (reg & !0x4000_0000).wrapping_add(self.or.max(0) as u32 * 0x800);
            if reg & 0x2000_0000 != 0 {
                if self.exec_on() && self.link == 0 {
                    return Err(String::from("script needs a sub-link"));
                }
                reg = (reg & !0x2000_0000).wrapping_add((self.link == 2) as u32 * 0x80);
            }
        }
        if reg & !0x00ff_fffc != 0 {
            return Err(format!("register {:#010x} out of range", reg));
        }
        Ok(reg)
    }

    fn rd32(&self, reg: u32) -> Result<u32, String> {
        let reg = self.nvreg(reg)?;
        Ok(if self.exec_on() { self.r.rd(reg) } else { 0 })
    }
    fn wr32(&mut self, reg: u32, val: u32) -> Result<(), String> {
        let reg = self.nvreg(reg)?;
        if self.exec_on() {
            if self.trace {
                kprintln!("nvidia:       R[{:#08x}] = {:#010x} (was {:#010x})", reg, val, self.r.rd(reg));
            }
            self.r.wr(reg, val);
            self.writes += 1;
        }
        Ok(())
    }
    fn mask(&mut self, reg: u32, mask: u32, val: u32) -> Result<u32, String> {
        let reg = self.nvreg(reg)?;
        if self.exec_on() {
            let tmp = self.r.rd(reg);
            let new = (tmp & !mask) | val;
            if self.trace {
                kprintln!("nvidia:       R[{:#08x}] = {:#010x} (was {:#010x})", reg, new, tmp);
            }
            self.r.wr(reg, new);
            self.writes += 1;
            return Ok(tmp);
        }
        Ok(0)
    }

    /// VGA CRTC registers (port 0x3d4/0x3d5), mirrored at BAR0 0x601000 (nouveau nvkm_rdvgai).
    fn rdvgai(&self, port: u16, index: u8) -> u8 {
        if !self.exec_on() {
            return 0;
        }
        self.r.wr8(0x601000 + port as u32, index);
        self.r.rd8(0x601000 + port as u32 + 1)
    }
    fn wrvgai(&mut self, port: u16, index: u8, value: u8) {
        if self.exec_on() {
            if self.trace {
                kprintln!("nvidia:       VGA {:#06x}[{:#04x}] = {:#04x}", port, index, value);
            }
            self.r.wr8(0x601000 + port as u32, index);
            self.r.wr8(0x601000 + port as u32 + 1, value);
            self.writes += 1;
        }
    }

    fn rdauxr(&self, addr: u32) -> u8 {
        match (self.aux, self.exec_on()) {
            (Some(ch), true) => super::dpcd(self.r, ch, addr, 1).ok().and_then(|v| v.first().copied()).unwrap_or(0),
            _ => 0,
        }
    }
    fn wrauxr(&mut self, addr: u32, data: u8) {
        if let (Some(ch), true) = (self.aux, self.exec_on()) {
            if self.trace {
                kprintln!("nvidia:       DPCD[{:#x}] = {:#04x}", addr, data);
            }
            if let Err(e) = super::dpcd_write(self.r, ch, addr, &[data]) {
                kprintln!("nvidia:       DPCD write failed: {}", e);
            }
            self.writes += 1;
        }
    }

    fn condition_met(&self, cond: u8) -> Result<bool, String> {
        let table = self.bios.init_table(6);
        if table == 0 {
            return Ok(false);
        }
        let e = table + cond as u32 * 12;
        let (reg, msk, val) = (self.bios.rd32(e), self.bios.rd32(e + 4), self.bios.rd32(e + 8));
        Ok(self.rd32(reg)? & msk == val)
    }

    fn script_table(&self, index: u8) -> u32 {
        let t = self.bios.init_table(0);
        if t == 0 {
            0
        } else {
            self.bios.rd16(t + index as u32 * 2) as u32
        }
    }

    /// nouveau nvbios_exec: run opcodes until INIT_DONE.
    fn exec(&mut self, mut off: u32) -> Result<(), String> {
        let b = self.bios;
        self.nested += 1;
        if self.nested > 8 {
            return Err(String::from("scripts nested too deeply"));
        }
        while off != 0 {
            self.steps += 1;
            if self.steps > 500_000 {
                return Err(String::from("script runs too long"));
            }
            let op = b.rd8(off);
            match op {
                0x71 => off = 0, // DONE
                0x72 => {
                    // RESUME
                    off += 1;
                    self.exec_set(true);
                }
                0x38 => {
                    // NOT
                    off += 1;
                    self.execute ^= 0x02;
                }
                0x3a => {
                    // GENERIC_CONDITION
                    let (cond, size) = (b.rd8(off + 1), b.rd8(off + 2));
                    off += 3;
                    match cond {
                        0 => {
                            // CONDITION_ID_INT_DP: an eDP panel
                            if self.exec_on() && self.conn_type != 0x47 {
                                self.exec_set(false);
                            }
                        }
                        1 | 2 => {
                            // CONDITION_ID_USE_SPPLL0/1
                            let found = self.outp.and_then(|o| b.dpout_match(6, o.or as u16 | (o.link as u16) << 6));
                            match found {
                                Some(info) => {
                                    if info.flags & cond == 0 {
                                        self.exec_set(false);
                                    }
                                }
                                None => {
                                    if self.exec_on() {
                                        kprintln!("nvidia:       script needs DisplayPort table data");
                                    }
                                }
                            }
                        }
                        5 => {
                            // CONDITION_ID_ASSR_SUPPORT
                            if self.rdauxr(0x0d) & 1 == 0 {
                                self.exec_set(false);
                            }
                        }
                        7 => self.exec_set(false), // CONDITION_ID_NO_PANEL_SEQ_DELAYS
                        _ => {
                            kprintln!("nvidia:       GENERIC_CONDITION {:#x} unknown, skipped", cond);
                            off += size as u32;
                        }
                    }
                }
                0x47 => {
                    // ANDN_REG
                    let (reg, mask) = (b.rd32(off + 1), b.rd32(off + 5));
                    off += 9;
                    self.mask(reg, mask, 0)?;
                }
                0x48 => {
                    // OR_REG
                    let (reg, mask) = (b.rd32(off + 1), b.rd32(off + 5));
                    off += 9;
                    self.mask(reg, 0, mask)?;
                }
                0x52 => {
                    // CR
                    let (addr, mask, data) = (b.rd8(off + 1), b.rd8(off + 2), b.rd8(off + 3));
                    off += 4;
                    let val = self.rdvgai(0x3d4, addr) & mask;
                    self.wrvgai(0x3d4, addr, val | data);
                }
                0x53 => {
                    // ZM_CR
                    let (addr, data) = (b.rd8(off + 1), b.rd8(off + 2));
                    off += 3;
                    self.wrvgai(0x3d4, addr, data);
                }
                0x54 => {
                    // ZM_CR_GROUP
                    let count = b.rd8(off + 1) as u32;
                    off += 2;
                    for _ in 0..count {
                        let (addr, data) = (b.rd8(off), b.rd8(off + 1));
                        off += 2;
                        self.wrvgai(0x3d4, addr, data);
                    }
                }
                0x56 => {
                    // CONDITION_TIME: wait (20 ms steps) for a condition
                    let (cond, retry) = (b.rd8(off + 1), b.rd8(off + 2) as u32);
                    off += 3;
                    if self.exec_on() {
                        let mut wait = (retry * 50).min(100);
                        let mut met = false;
                        while wait > 0 {
                            if self.condition_met(cond)? {
                                met = true;
                                break;
                            }
                            super::mdelay(20);
                            wait -= 1;
                        }
                        if !met {
                            kprintln!("nvidia:       condition {} never met", cond);
                            self.exec_set(false);
                        }
                    }
                }
                0x57 => {
                    // LTIME
                    let ms = b.rd16(off + 1) as u64;
                    off += 3;
                    if self.exec_on() {
                        super::mdelay(ms);
                    }
                }
                0x58 => {
                    // ZM_REG_SEQUENCE
                    let (mut base, count) = (b.rd32(off + 1), b.rd8(off + 5) as u32);
                    off += 6;
                    for _ in 0..count {
                        let data = b.rd32(off);
                        off += 4;
                        self.wr32(base, data)?;
                        base = base.wrapping_add(4);
                    }
                }
                0x5b => {
                    // SUB_DIRECT
                    let addr = b.rd16(off + 1) as u32;
                    if self.exec_on() {
                        self.exec(addr)?;
                    }
                    off += 3;
                }
                0x5c => {
                    // JUMP
                    let addr = b.rd16(off + 1) as u32;
                    off = if self.exec_on() { addr } else { off + 3 };
                }
                0x5f => {
                    // COPY_NV_REG
                    let (sreg, shift, smask, sxor) = (b.rd32(off + 1), b.rd8(off + 5), b.rd32(off + 6), b.rd32(off + 10));
                    let (dreg, dmask) = (b.rd32(off + 14), b.rd32(off + 18));
                    off += 22;
                    let v = self.rd32(sreg)?;
                    let data = if shift < 0x80 { v >> shift } else { v << (0x100 - shift as u32) };
                    self.mask(dreg, !dmask, (data & smask) ^ sxor)?;
                }
                0x6b => {
                    // SUB
                    let index = b.rd8(off + 1);
                    let addr = self.script_table(index);
                    if addr != 0 && self.exec_on() {
                        self.exec(addr)?;
                    }
                    off += 2;
                }
                0x6e => {
                    // NV_REG: R = (R & mask) | data
                    let (reg, mask, data) = (b.rd32(off + 1), b.rd32(off + 5), b.rd32(off + 9));
                    off += 13;
                    self.mask(reg, !mask, data)?;
                }
                0x6f => {
                    // MACRO
                    let m = b.rd8(off + 1) as u32;
                    let table = b.init_table(4);
                    if table != 0 {
                        let (addr, data) = (b.rd32(table + m * 8), b.rd32(table + m * 8 + 4));
                        self.wr32(addr, data)?;
                    }
                    off += 2;
                }
                0x73 => {
                    // STRAP_CONDITION
                    let (mask, value) = (b.rd32(off + 1), b.rd32(off + 5));
                    off += 9;
                    if self.rd32(0x101000)? & mask != value {
                        self.exec_set(false);
                    }
                }
                0x74 => {
                    // TIME (microseconds)
                    let us = b.rd16(off + 1) as u64;
                    off += 3;
                    if self.exec_on() {
                        if us < 1000 {
                            super::udelay(us);
                        } else {
                            super::mdelay((us + 900) / 1000);
                        }
                    }
                }
                0x75 => {
                    // CONDITION
                    let cond = b.rd8(off + 1);
                    off += 2;
                    if !self.condition_met(cond)? {
                        self.exec_set(false);
                    }
                }
                0x77 => {
                    // ZM_REG16
                    let (addr, data) = (b.rd32(off + 1), b.rd16(off + 5) as u32);
                    off += 7;
                    self.wr32(addr, data)?;
                }
                0x7a => {
                    // ZM_REG
                    let (addr, mut data) = (b.rd32(off + 1), b.rd32(off + 5));
                    off += 9;
                    if addr == 0x200 {
                        data |= 1;
                    }
                    self.wr32(addr, data)?;
                }
                0x90 => {
                    // COPY_ZM_REG
                    let (sreg, dreg) = (b.rd32(off + 1), b.rd32(off + 5));
                    off += 9;
                    let v = self.rd32(sreg)?;
                    self.wr32(dreg, v)?;
                }
                0x91 => {
                    // ZM_REG_GROUP
                    let (addr, count) = (b.rd32(off + 1), b.rd8(off + 5) as u32);
                    off += 6;
                    for _ in 0..count {
                        let data = b.rd32(off);
                        off += 4;
                        self.wr32(addr, data)?;
                    }
                }
                0x96 => {
                    // XLAT
                    let (saddr, sshift, smask, index) = (b.rd32(off + 1), b.rd8(off + 5), b.rd8(off + 6), b.rd8(off + 7));
                    let (daddr, dmask, shift) = (b.rd32(off + 8), b.rd32(off + 12), b.rd8(off + 16));
                    off += 17;
                    let v = self.rd32(saddr)?;
                    let data = (if sshift < 0x80 { v >> sshift } else { v << (0x100 - sshift as u32) }) & smask as u32;
                    let table = b.init_table(0x10);
                    let x = if table != 0 {
                        let d = b.rd16(table + index as u32 * 2) as u32;
                        if d != 0 {
                            b.rd8(d + data) as u32
                        } else {
                            0
                        }
                    } else {
                        0
                    };
                    self.mask(daddr, !dmask, x << shift)?;
                }
                0x97 => {
                    // ZM_MASK_ADD
                    let (addr, mask, add) = (b.rd32(off + 1), b.rd32(off + 5), b.rd32(off + 9));
                    off += 13;
                    let v = self.rd32(addr)?;
                    self.wr32(addr, (v & mask) | (v.wrapping_add(add) & !mask))?;
                }
                0x98 => {
                    // AUXCH: DPCD &= mask |= data
                    let (addr, count) = (b.rd32(off + 1), b.rd8(off + 5) as u32);
                    off += 6;
                    for _ in 0..count {
                        let (mask, data) = (b.rd8(off), b.rd8(off + 1));
                        off += 2;
                        let v = self.rdauxr(addr) & mask;
                        self.wrauxr(addr, v | data);
                    }
                }
                0x99 => {
                    // ZM_AUXCH
                    let (addr, count) = (b.rd32(off + 1), b.rd8(off + 5) as u32);
                    off += 6;
                    for _ in 0..count {
                        let data = b.rd8(off);
                        off += 1;
                        self.wrauxr(addr, data);
                    }
                }
                0x32 => {
                    // IO_RESTRICT_PROG: one of several values for a register, picked by a strap
                    let (port, index, mask, shift, count, reg) = (b.rd16(off + 1), b.rd8(off + 3), b.rd8(off + 4), b.rd8(off + 5), b.rd8(off + 6) as u32, b.rd32(off + 7));
                    off += 11;
                    let conf = ((self.rdvgai(port, index) & mask) >> (shift & 7)) as u32;
                    for k in 0..count {
                        if k == conf {
                            self.wr32(reg, b.rd32(off))?;
                        }
                        off += 4;
                    }
                }
                0x33 => {
                    // REPEAT: the stretch up to END_REPEAT, count times
                    let count = b.rd8(off + 1);
                    let outer = self.repeat;
                    off += 2;
                    self.repeat = off;
                    self.repend = off;
                    for _ in 0..count {
                        self.exec(self.repeat)?;
                    }
                    off = self.repend;
                    self.repeat = outer;
                }
                0x36 => {
                    // END_REPEAT
                    off += 1;
                    if self.repeat != 0 {
                        self.repend = off;
                        off = 0;
                    }
                }
                0x34 => {
                    // IO_RESTRICT_PLL
                    let (port, index, mask, shift, iofc, count, reg) = (b.rd16(off + 1), b.rd8(off + 3), b.rd8(off + 4), b.rd8(off + 5), b.rd8(off + 6) as i8, b.rd8(off + 7) as u32, b.rd32(off + 8));
                    off += 12;
                    let conf = ((self.rdvgai(port, index) & mask) >> (shift & 7)) as u32;
                    for k in 0..count {
                        if k == conf {
                            let mut khz = b.rd16(off) as u32 * 10;
                            if iofc > 0 && self.io_flag_condition_met(iofc as u8) {
                                khz *= 2;
                            }
                            self.prog_pll(reg, khz);
                        }
                        off += 2;
                    }
                }
                0x37 => {
                    // COPY: part of a register into a VGA register
                    let (reg, shift, smask, port, index, mask) = (b.rd32(off + 1), b.rd8(off + 5), b.rd8(off + 6), b.rd16(off + 7), b.rd8(off + 9), b.rd8(off + 10));
                    off += 11;
                    let v = self.rd32(reg)?;
                    let shifted = if shift < 0x80 { v.checked_shr(shift as u32).unwrap_or(0) } else { v.checked_shl(0x100 - shift as u32).unwrap_or(0) };
                    let data = (self.rdvgai(port, index) & mask) | (shifted as u8 & smask);
                    self.wrvgai(port, index, data);
                }
                0x39 => {
                    // IO_FLAG_CONDITION
                    let cond = b.rd8(off + 1);
                    off += 2;
                    if !self.io_flag_condition_met(cond) {
                        self.exec_set(false);
                    }
                }
                0x3b | 0x3c => {
                    // IO_MASK_OR, IO_OR: the output's bit in a VGA register
                    let index = b.rd8(off + 1);
                    off += 2;
                    let or = self.outp.map_or(0, |o| (o.or as u32).trailing_zeros().min(7));
                    let data = self.rdvgai(0x3d4, index);
                    self.wrvgai(0x3d4, index, if op == 0x3b { data & !(1 << or) } else { data | 1 << or });
                }
                0x49 => {
                    // IDX_ADDR_LATCHED
                    let (creg, dreg, mask, data, count) = (b.rd32(off + 1), b.rd32(off + 5), b.rd32(off + 9), b.rd32(off + 13), b.rd8(off + 17));
                    off += 18;
                    for _ in 0..count {
                        let (iaddr, idata) = (b.rd8(off) as u32, b.rd8(off + 1) as u32);
                        off += 2;
                        self.wr32(dreg, idata)?;
                        self.mask(creg, !mask, data | iaddr)?;
                    }
                }
                0x4a => {
                    // IO_RESTRICT_PLL2
                    let (port, index, mask, shift, count, reg) = (b.rd16(off + 1), b.rd8(off + 3), b.rd8(off + 4), b.rd8(off + 5), b.rd8(off + 6) as u32, b.rd32(off + 7));
                    off += 11;
                    let conf = ((self.rdvgai(port, index) & mask) >> (shift & 7)) as u32;
                    for k in 0..count {
                        if k == conf {
                            self.prog_pll(reg, b.rd32(off));
                        }
                        off += 4;
                    }
                }
                0x4b => {
                    // PLL2
                    let (reg, khz) = (b.rd32(off + 1), b.rd32(off + 5));
                    off += 9;
                    self.prog_pll(reg, khz);
                }
                0x4c | 0x4d => {
                    // I2C_BYTE, ZM_I2C_BYTE: a chip on the board's I2C (not driven: counted)
                    let count = b.rd8(off + 3) as u32;
                    off += 4 + count * if op == 0x4c { 3 } else { 2 };
                    if self.exec_on() {
                        self.skipped += 1;
                    }
                }
                0x4e => {
                    // ZM_I2C
                    off += 4 + b.rd8(off + 3) as u32;
                    if self.exec_on() {
                        self.skipped += 1;
                    }
                }
                0x4f => {
                    // TMDS
                    let (tmds, addr, mask, data) = (b.rd8(off + 1), b.rd8(off + 2) as u32, b.rd8(off + 3) as u32, b.rd8(off + 4) as u32);
                    off += 5;
                    let reg = self.tmds_reg(tmds);
                    if reg != 0 {
                        self.wr32(reg, addr | 0x0001_0000)?;
                        let v = self.rd32(reg + 4)?;
                        self.wr32(reg + 4, data | (v & mask))?;
                        self.wr32(reg, addr)?;
                    }
                }
                0x50 => {
                    // ZM_TMDS_GROUP
                    let (tmds, count) = (b.rd8(off + 1), b.rd8(off + 2));
                    off += 3;
                    let reg = self.tmds_reg(tmds);
                    for _ in 0..count {
                        let (addr, data) = (b.rd8(off) as u32, b.rd8(off + 1) as u32);
                        off += 2;
                        if reg != 0 {
                            self.wr32(reg + 4, data)?;
                            self.wr32(reg, addr)?;
                        }
                    }
                }
                0x51 => {
                    // CR_IDX_ADR_LATCH
                    let (addr0, addr1, mut base, count) = (b.rd8(off + 1), b.rd8(off + 2), b.rd8(off + 3), b.rd8(off + 4));
                    off += 5;
                    let save0 = self.rdvgai(0x3d4, addr0);
                    for _ in 0..count {
                        let data = b.rd8(off);
                        off += 1;
                        self.wrvgai(0x3d4, addr0, base);
                        base = base.wrapping_add(1);
                        self.wrvgai(0x3d4, addr1, data);
                    }
                    self.wrvgai(0x3d4, addr0, save0);
                }
                0x59 => {
                    // PLL_INDIRECT
                    let (reg, addr) = (b.rd32(off + 1), b.rd16(off + 5) as u32);
                    off += 7;
                    self.prog_pll(reg, b.rd16(addr) as u32 * 1000);
                }
                0x5a => {
                    // ZM_REG_INDIRECT
                    let (reg, addr) = (b.rd32(off + 1), b.rd16(off + 5) as u32);
                    off += 7;
                    self.wr32(reg, b.rd32(addr))?;
                }
                0x5e | 0x9a => {
                    // I2C_IF, I2C_LONG_IF: what a chip on the board's I2C says. Not asked, so
                    // not so (as nouveau without that I2C bus).
                    off += if op == 0x5e { 6 } else { 7 };
                    if self.exec_on() {
                        self.skipped += 1;
                    }
                    self.exec_set(false);
                }
                0x62 => {
                    // ZM_INDEX_IO
                    let (port, index, data) = (b.rd16(off + 1), b.rd8(off + 3), b.rd8(off + 4));
                    off += 5;
                    self.wrvgai(port, index, data);
                }
                0x63 => off += 1, // COMPUTE_MEM: nothing to do from GeForce 8 on
                0x65 => {
                    // RESET
                    let (reg, data1, data2) = (b.rd32(off + 1), b.rd32(off + 5), b.rd32(off + 9));
                    off += 13;
                    self.force(true);
                    let saved = self.mask(0x00184c, 0x0000_0f00, 0)?;
                    self.wr32(reg, data1)?;
                    super::udelay(10);
                    self.wr32(reg, data2)?;
                    self.wr32(0x00184c, saved)?;
                    self.mask(0x001850, 1, 0)?;
                    self.force(false);
                }
                // CONFIGURE_MEM, CONFIGURE_CLK, CONFIGURE_PREINIT: only in VBIOSes older than
                // any chip this runs on, where they end the script.
                0x66 | 0x67 | 0x68 => off = 0,
                0x69 => {
                    // IO
                    let (port, mask, data) = (b.rd16(off + 1), b.rd8(off + 3), b.rd8(off + 4));
                    off += 5;
                    if port == 0x3c3 && data == 1 {
                        // Waking the display's clocks (nouveau init_io).
                        self.mask(0x614100, 0xf080_0000, 0x0080_0000)?;
                        self.mask(0x00e18c, 0x0002_0000, 0x0002_0000)?;
                        self.mask(0x614900, 0xf080_0000, 0x0080_0000)?;
                        self.mask(0x000200, 0x4000_0000, 0)?;
                        if self.exec_on() {
                            super::mdelay(10);
                        }
                        self.mask(0x00e18c, 0x0002_0000, 0)?;
                        self.mask(0x000200, 0x4000_0000, 0x4000_0000)?;
                        self.wr32(0x614100, 0x0080_0018)?;
                        self.wr32(0x614900, 0x0080_0018)?;
                        if self.exec_on() {
                            super::mdelay(10);
                        }
                        self.wr32(0x614100, 0x1000_0018)?;
                        self.wr32(0x614900, 0x1000_0018)?;
                    }
                    let value = self.rdport(port) & mask;
                    self.wrport(port, data | value);
                }
                0x6d => {
                    // RAM_CONDITION
                    let (mask, value) = (b.rd8(off + 1) as u32, b.rd8(off + 2) as u32);
                    off += 3;
                    if self.rd32(0x100000)? & mask != value {
                        self.exec_set(false);
                    }
                }
                0x76 => {
                    // IO_CONDITION
                    let cond = b.rd8(off + 1);
                    off += 2;
                    if !self.io_condition_met(cond) {
                        self.exec_set(false);
                    }
                }
                0x78 => {
                    // INDEX_IO
                    let (port, index, mask, data) = (b.rd16(off + 1), b.rd8(off + 3), b.rd8(off + 4), b.rd8(off + 5));
                    off += 6;
                    let value = self.rdvgai(port, index) & mask;
                    self.wrvgai(port, index, data | value);
                }
                0x79 => {
                    // PLL
                    let (reg, khz) = (b.rd32(off + 1), b.rd16(off + 5) as u32 * 10);
                    off += 7;
                    self.prog_pll(reg, khz);
                }
                0x87 => {
                    // RAM_RESTRICT_PLL: a clock for this board's memory configuration
                    let ty = b.rd8(off + 1) as u32;
                    let (count, strap) = (self.ramcfg_count(), self.ramcfg_index());
                    off += 2;
                    for k in 0..count {
                        if k == strap {
                            self.prog_pll(ty, b.rd32(off));
                        }
                        off += 4;
                    }
                }
                0x8c | 0x8d | 0x92 => off += 1, // RESET_BEGUN, RESET_END, reserved
                0xaa => off += 4,               // reserved
                0x8e => {
                    // GPIO: every line to its starting state
                    off += 1;
                    self.gpio_reset(&[])?;
                }
                0xa9 => {
                    // GPIO_NE: every line but the functions listed
                    let count = b.rd8(off + 1) as u32;
                    let except: Vec<u8> = (0..count).map(|k| b.rd8(off + 2 + k)).collect();
                    off += 2 + count;
                    self.gpio_reset(&except)?;
                }
                0x8f => {
                    // RAM_RESTRICT_ZM_REG_GROUP: registers for this board's memory configuration
                    let (mut addr, incr, num) = (b.rd32(off + 1), b.rd8(off + 5) as u32, b.rd8(off + 6) as u32);
                    let (count, index) = (self.ramcfg_count(), self.ramcfg_index());
                    off += 7;
                    for _ in 0..num {
                        for j in 0..count {
                            if j == index {
                                self.wr32(addr, b.rd32(off))?;
                            }
                            off += 4;
                        }
                        addr = addr.wrapping_add(incr);
                    }
                }
                _ => return Err(format!("unknown opcode {:#04x} at {:#06x}", op, off)),
            }
        }
        self.nested -= 1;
        Ok(())
    }
}
