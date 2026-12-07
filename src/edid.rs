//! What a monitor says about itself (EDID, and its CTA-861 extension): every picture timing
//! it offers, each with its refresh rate, so the drivers that light monitors themselves
//! (Intel, NVIDIA) and Settings > Display read one list. Kernel-free (`tools/nvtest` checks
//! it with real monitors' EDIDs).
//!
//! The timings, in order: the detailed ones (the base block's, the preferred first, then the
//! extension's), the CTA modes listed by number (exact, from CTA-861's table), and the
//! standard timings (VESA's DMT where it has one, else worked out by CVT's reduced
//! blanking, as digital monitors take them). Interlaced ones are left out.

use alloc::vec::Vec;

/// A picture timing (pixels and lines: active, sync start, sync end, total).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub clock_khz: u32,
    pub hact: u32,
    pub hss: u32,
    pub hse: u32,
    pub htot: u32,
    pub vact: u32,
    pub vss: u32,
    pub vse: u32,
    pub vtot: u32,
    /// Sync pulses positive (else negative).
    pub hpos: bool,
    pub vpos: bool,
}

impl Timing {
    /// The refresh rate in hundredths of a hertz.
    pub fn hz100(&self) -> u32 {
        (self.clock_khz as u64 * 100_000 / (self.htot as u64 * self.vtot as u64).max(1)) as u32
    }

    fn sane(&self) -> bool {
        self.hact >= 320 && self.vact >= 200 && self.hss >= self.hact && self.hse >= self.hss && self.htot >= self.hse && self.vss >= self.vact && self.vse >= self.vss && self.vtot >= self.vse && self.clock_khz > 0
    }
}

/// "59.95 Hz", "144 Hz".
pub fn hz_text(hz100: u32) -> alloc::string::String {
    if hz100 % 100 == 0 {
        alloc::format!("{} Hz", hz100 / 100)
    } else {
        alloc::format!("{}.{:02} Hz", hz100 / 100, hz100 % 100)
    }
}

fn dtd(d: &[u8]) -> Option<Timing> {
    let clock = (d[0] as u32 | (d[1] as u32) << 8) * 10;
    if clock == 0 || d[17] & 0x80 != 0 {
        return None; // a descriptor (the name, the ranges), or interlaced
    }
    let hact = d[2] as u32 | (d[4] as u32 & 0xF0) << 4;
    let hbl = d[3] as u32 | (d[4] as u32 & 0x0F) << 8;
    let vact = d[5] as u32 | (d[7] as u32 & 0xF0) << 4;
    let vbl = d[6] as u32 | (d[7] as u32 & 0x0F) << 8;
    let hso = d[8] as u32 | (d[11] as u32 & 0xC0) << 2;
    let hsw = d[9] as u32 | (d[11] as u32 & 0x30) << 4;
    let vso = (d[10] as u32) >> 4 | (d[11] as u32 & 0x0C) << 2;
    let vsw = (d[10] as u32 & 0x0F) | (d[11] as u32 & 0x03) << 4;
    let digital = d[17] & 0x18 == 0x18;
    let t = Timing {
        clock_khz: clock,
        hact,
        hss: hact + hso,
        hse: hact + hso + hsw,
        htot: hact + hbl,
        vact,
        vss: vact + vso,
        vse: vact + vso + vsw,
        vtot: vact + vbl,
        hpos: digital && d[17] & 2 != 0,
        vpos: digital && d[17] & 4 != 0,
    };
    t.sane().then_some(t)
}

fn t(clock_khz: u32, h: [u32; 4], v: [u32; 4], hpos: bool, vpos: bool) -> Timing {
    Timing { clock_khz, hact: h[0], hss: h[1], hse: h[2], htot: h[3], vact: v[0], vss: v[1], vse: v[2], vtot: v[3], hpos, vpos }
}

/// A CTA-861 mode by its number (the progressive ones a monitor or TV commonly lists).
pub fn vic(n: u8) -> Option<Timing> {
    let p = true;
    Some(match n {
        1 => t(25_175, [640, 656, 752, 800], [480, 490, 492, 525], false, false),
        2 | 3 => t(27_000, [720, 736, 798, 858], [480, 489, 495, 525], false, false),
        4 => t(74_250, [1280, 1390, 1430, 1650], [720, 725, 730, 750], p, p),
        16 => t(148_500, [1920, 2008, 2052, 2200], [1080, 1084, 1089, 1125], p, p),
        17 | 18 => t(27_000, [720, 732, 796, 864], [576, 581, 586, 625], false, false),
        19 => t(74_250, [1280, 1720, 1760, 1980], [720, 725, 730, 750], p, p),
        31 => t(148_500, [1920, 2448, 2492, 2640], [1080, 1084, 1089, 1125], p, p),
        32 => t(74_250, [1920, 2558, 2602, 2750], [1080, 1084, 1089, 1125], p, p),
        33 => t(74_250, [1920, 2448, 2492, 2640], [1080, 1084, 1089, 1125], p, p),
        34 => t(74_250, [1920, 2008, 2052, 2200], [1080, 1084, 1089, 1125], p, p),
        47 => t(148_500, [1280, 1390, 1430, 1650], [720, 725, 730, 750], p, p),
        63 => t(297_000, [1920, 2008, 2052, 2200], [1080, 1084, 1089, 1125], p, p),
        64 => t(297_000, [1920, 2448, 2492, 2640], [1080, 1084, 1089, 1125], p, p),
        93 => t(297_000, [3840, 5116, 5204, 5500], [2160, 2168, 2178, 2250], p, p),
        94 => t(297_000, [3840, 4896, 4984, 5280], [2160, 2168, 2178, 2250], p, p),
        95 => t(297_000, [3840, 4016, 4104, 4400], [2160, 2168, 2178, 2250], p, p),
        96 => t(594_000, [3840, 4896, 4984, 5280], [2160, 2168, 2178, 2250], p, p),
        97 => t(594_000, [3840, 4016, 4104, 4400], [2160, 2168, 2178, 2250], p, p),
        _ => return None,
    })
}

/// A standard timing (width, height, refresh): VESA's DMT for the common ones, else CVT's
/// reduced blanking (version 1), which digital monitors take.
pub fn standard(w: u32, h: u32, hz: u32) -> Option<Timing> {
    let p = true;
    let dmt = match (w, h, hz) {
        (640, 480, 60) => Some(t(25_175, [640, 656, 752, 800], [480, 490, 492, 525], false, false)),
        (800, 600, 60) => Some(t(40_000, [800, 840, 968, 1056], [600, 601, 605, 628], p, p)),
        (1024, 768, 60) => Some(t(65_000, [1024, 1048, 1184, 1344], [768, 771, 777, 806], false, false)),
        (1024, 768, 75) => Some(t(78_750, [1024, 1040, 1136, 1312], [768, 769, 772, 800], p, p)),
        (1152, 864, 75) => Some(t(108_000, [1152, 1216, 1344, 1600], [864, 865, 868, 900], p, p)),
        (1280, 720, 60) => vic(4),
        (1280, 800, 60) => Some(t(71_000, [1280, 1328, 1360, 1440], [800, 803, 809, 823], p, false)),
        (1280, 1024, 60) => Some(t(108_000, [1280, 1328, 1440, 1688], [1024, 1025, 1028, 1066], p, p)),
        (1280, 1024, 75) => Some(t(135_000, [1280, 1296, 1440, 1688], [1024, 1025, 1028, 1066], p, p)),
        (1440, 900, 60) => Some(t(88_750, [1440, 1488, 1520, 1600], [900, 903, 909, 926], p, false)),
        (1600, 900, 60) => Some(t(108_000, [1600, 1624, 1704, 1800], [900, 901, 904, 1000], p, p)),
        (1680, 1050, 60) => Some(t(119_000, [1680, 1728, 1760, 1840], [1050, 1053, 1059, 1080], p, false)),
        (1920, 1080, 60) => vic(16),
        (1920, 1200, 60) => Some(t(154_000, [1920, 1968, 2000, 2080], [1200, 1203, 1209, 1235], p, false)),
        _ => None,
    };
    if dmt.is_some() {
        return dmt;
    }
    if w < 320 || h < 200 || hz < 24 || hz > 360 {
        return None;
    }
    // CVT reduced blanking: 160 pixels of blanking (48 front porch, 32 sync), at least
    // 460 us of vertical blanking (3 lines front porch, the sync's length by the shape,
    // at least 6 behind), the clock in steps of 0.25 MHz.
    let vsync = match (w * 3 == h * 4, w * 9 == h * 16, w * 10 == h * 16, w * 4 == h * 5, w * 9 == h * 15) {
        (true, ..) => 4,
        (_, true, ..) => 5,
        (_, _, true, ..) => 6,
        (.., true, _) | (.., true) => 7,
        _ => 10,
    };
    let period_ns = (1_000_000_000 / hz as u64).saturating_sub(460_000) / h as u64; // a line, ns
    let vbi = (460_000 / period_ns.max(1)) as u32 + 1;
    let vblank = vbi.max(3 + vsync + 6);
    let (htot, vtot) = (w + 160, h + vblank);
    let clock = (htot as u64 * vtot as u64 * hz as u64 / 1000) / 250 * 250;
    let tm = Timing { clock_khz: clock as u32, hact: w, hss: w + 48, hse: w + 80, htot, vact: h, vss: h + 3, vse: h + 3 + vsync, vtot, hpos: true, vpos: false };
    tm.sane().then_some(tm)
}

/// Every progressive timing the monitor offers (the preferred first), each once.
pub fn timings(e: &[u8]) -> Vec<Timing> {
    let mut out: Vec<Timing> = Vec::new();
    let add = |tm: Option<Timing>, out: &mut Vec<Timing>| {
        if let Some(tm) = tm {
            if !out.iter().any(|o| (o.hact, o.vact) == (tm.hact, tm.vact) && o.hz100().abs_diff(tm.hz100()) < 20) {
                out.push(tm);
            }
        }
    };
    if e.len() < 128 || e[0..8] != [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0] {
        return out;
    }
    for k in 0..4 {
        add(dtd(&e[54 + k * 18..72 + k * 18]), &mut out);
    }
    // CTA-861 extensions: their detailed timings, and the modes they list by number.
    let mut vics = Vec::new();
    for b in 1..=(e[126] as usize) {
        let x = match e.get(b * 128..b * 128 + 128) {
            Some(x) if x[0] == 2 => x,
            _ => continue,
        };
        let dto = (x[2] as usize).clamp(4, 127);
        let mut i = 4;
        while i < dto {
            let (tag, len) = (x[i] >> 5, (x[i] & 31) as usize);
            if tag == 2 {
                vics.extend(x[i + 1..(i + 1 + len).min(dto)].iter().map(|v| v & 0x7F));
            }
            i += 1 + len;
        }
        let mut j = dto;
        while j + 18 <= 127 {
            add(dtd(&x[j..j + 18]), &mut out);
            j += 18;
        }
    }
    for v in vics {
        add(vic(v), &mut out);
    }
    // Standard timings: (width / 8 - 31), the shape and (refresh - 60).
    for k in 0..8 {
        let (a, b) = (e[38 + 2 * k], e[39 + 2 * k]);
        if a <= 1 {
            continue;
        }
        let w = (a as u32 + 31) * 8;
        let h = match b >> 6 {
            0 if e[18] == 1 && e[19] < 3 => w,
            0 => w * 10 / 16,
            1 => w * 3 / 4,
            2 => w * 4 / 5,
            _ => w * 9 / 16,
        };
        add(standard(w, h, (b & 0x3F) as u32 + 60), &mut out);
    }
    out
}

/// The refresh rates (hundredths of a hertz) offered at w x h, fastest first.
pub fn rates_at(e: &[u8], w: u32, h: u32) -> Vec<u32> {
    let mut v: Vec<u32> = timings(e).iter().filter(|t| (t.hact, t.vact) == (w, h)).map(|t| t.hz100()).collect();
    v.sort_unstable_by(|a, b| b.cmp(a));
    v.dedup();
    v
}

/// The timing to light the monitor with at refresh `hz100` (hundredths of a hertz), among
/// those `fits` takes (`size`: only that size, if given): the monitor's own size (its
/// preferred timing's) when one fits, else the biggest picture no bigger than that (a 1440p
/// monitor that also takes 4K for TVs isn't sent 4K), at the rate nearest the one wanted.
pub fn pick(e: &[u8], hz100: u32, size: Option<(u32, u32)>, fits: impl Fn(&Timing) -> bool) -> Option<Timing> {
    let all = timings(e);
    let native = all.first().map(|t| (t.hact, t.vact));
    let ok: Vec<Timing> = all.into_iter().filter(|t| fits(t) && size.is_none_or(|s| (t.hact, t.vact) == s)).collect();
    let area = |t: &Timing| t.hact * t.vact;
    let pool: Vec<Timing> = match native {
        Some(n) if size.is_none() && ok.iter().any(|t| (t.hact, t.vact) == n) => ok.into_iter().filter(|t| (t.hact, t.vact) == n).collect(),
        Some(n) if size.is_none() && ok.iter().any(|t| area(t) <= n.0 * n.1) => ok.into_iter().filter(|t| area(t) <= n.0 * n.1).collect(),
        _ => ok,
    };
    let biggest = pool.iter().map(area).max()?;
    pool.into_iter().filter(|t| area(t) == biggest).min_by_key(|t| (t.hz100().abs_diff(hz100), u32::MAX - t.hz100()))
}
