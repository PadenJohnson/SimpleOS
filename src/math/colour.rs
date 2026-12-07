//! Colour: what the numbers in a pixel mean as light, as people see it, and as the colour of
//! a light.
//!
//! - **sRGB and linear light.** A pixel's 0 to 255 are sRGB: spaced as the eye spaces
//!   brightness, not as light adds up. Adding, mixing, blurring and white balance are right
//!   only on linear light (IEC 61966-2-1's curve), so there and back (and as tables).
//! - **OKLab** (Björn Ottosson, 2020): lightness and two colour axes spaced as people judge
//!   difference, so the same step looks the same size anywhere; its polar form (lightness,
//!   chroma, hue) changes how colourful a colour is without changing its hue or lightness.
//! - **The colour of a light** by its temperature (the Planckian locus as Kim et al. fitted
//!   it, 1667 K to 25,000 K) and tint (off the locus towards green or magenta, as Duv): the
//!   gains that make a picture look lit by another light (white balance, a warmer screen at
//!   night), and the other way, which temperature and tint a light's colour is.
//! - **A picture's main colours** (k-means in OKLab), and the contrast between two colours
//!   (WCAG 2's ratio), for a colour to pick out of a wallpaper that text can sit on.

use alloc::vec;
use alloc::vec::Vec;

/// An sRGB value (0 to 1) as linear light.
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        libm::powf((c + 0.055) / 1.055, 2.4)
    }
}

/// Linear light (0 to 1) as an sRGB value.
pub fn linear_to_srgb(l: f32) -> f32 {
    if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * libm::powf(l, 1.0 / 2.4) - 0.055
    }
}

/// Each byte as linear light (0 to 1).
pub fn linear_table() -> [f32; 256] {
    let mut t = [0.0f32; 256];
    for (v, o) in t.iter_mut().enumerate() {
        *o = srgb_to_linear(v as f32 / 255.0);
    }
    t
}

/// Each byte as linear light in 12 bits (0 to 4095), and back: integer pipelines' tables.
pub fn linear_table_12() -> [u16; 256] {
    let mut t = [0u16; 256];
    for (v, o) in t.iter_mut().enumerate() {
        *o = (srgb_to_linear(v as f32 / 255.0) * 4095.0 + 0.5) as u16;
    }
    t
}

pub fn srgb_table_12() -> [u8; 4096] {
    let mut t = [0u8; 4096];
    for (v, o) in t.iter_mut().enumerate() {
        *o = (linear_to_srgb(v as f32 / 4095.0) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    }
    t
}

/// A pixel (0xRRGGBB) as linear light, and back (rounded, clipped).
pub fn unpack(p: u32) -> [f32; 3] {
    [srgb_to_linear(((p >> 16) & 255) as f32 / 255.0), srgb_to_linear(((p >> 8) & 255) as f32 / 255.0), srgb_to_linear((p & 255) as f32 / 255.0)]
}

pub fn pack(c: [f32; 3]) -> u32 {
    let b = |v: f32| (linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0 + 0.5) as u32;
    b(c[0]) << 16 | b(c[1]) << 8 | b(c[2])
}

/// How bright linear light looks (relative luminance, Y: Rec. 709's weights).
pub fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// WCAG 2's contrast between two colours (linear light): 1 (the same) to 21 (black and
/// white). 4.5 is what ordinary text needs to be read easily.
pub fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

// ---- OKLab ------------------------------------------------------------------------------

/// Linear sRGB as OKLab (lightness 0 to 1, a: green to red, b: blue to yellow).
pub fn oklab(c: [f32; 3]) -> [f32; 3] {
    let l = 0.412_221_47 * c[0] + 0.536_332_55 * c[1] + 0.051_445_995 * c[2];
    let m = 0.211_903_5 * c[0] + 0.680_699_5 * c[1] + 0.107_396_96 * c[2];
    let s = 0.088_302_46 * c[0] + 0.281_718_85 * c[1] + 0.629_978_7 * c[2];
    let (l, m, s) = (libm::cbrtf(l), libm::cbrtf(m), libm::cbrtf(s));
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// OKLab as linear sRGB (out of range where the colour can't be shown).
pub fn from_oklab(lab: [f32; 3]) -> [f32; 3] {
    let l = lab[0] + 0.396_337_78 * lab[1] + 0.215_803_76 * lab[2];
    let m = lab[0] - 0.105_561_346 * lab[1] - 0.063_854_17 * lab[2];
    let s = lab[0] - 0.089_484_18 * lab[1] - 1.291_485_5 * lab[2];
    let (l, m, s) = (l * l * l, m * m * m, s * s * s);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

/// OKLab's polar form: lightness, chroma (how colourful) and hue (radians).
pub fn oklch(c: [f32; 3]) -> [f32; 3] {
    let [l, a, b] = oklab(c);
    [l, libm::sqrtf(a * a + b * b), libm::atan2f(b, a)]
}

pub fn from_oklch(lch: [f32; 3]) -> [f32; 3] {
    from_oklab([lch[0], lch[1] * libm::cosf(lch[2]), lch[1] * libm::sinf(lch[2])])
}

/// How different two colours look (the distance in OKLab; about 0.02 is just noticeable).
pub fn difference(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (p, q) = (oklab(a), oklab(b));
    libm::sqrtf((p[0] - q[0]) * (p[0] - q[0]) + (p[1] - q[1]) * (p[1] - q[1]) + (p[2] - q[2]) * (p[2] - q[2]))
}

/// Whether linear light can be shown (each channel 0 to 1, within rounding).
pub fn shown(c: [f32; 3]) -> bool {
    c.iter().all(|&v| (-1e-4..=1.0 + 1e-4).contains(&v))
}

/// The colour of this lightness and hue with as much of `chroma` as the screen can show
/// (less only if it must: hue and lightness are kept, as CSS Color 4 maps colours).
pub fn fit(lightness: f32, chroma: f32, hue: f32) -> [f32; 3] {
    let at = |c: f32| from_oklch([lightness, c, hue]);
    if shown(at(chroma)) {
        return at(chroma).map(|v| v.clamp(0.0, 1.0));
    }
    let (mut lo, mut hi) = (0.0f32, chroma);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if shown(at(mid)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(lo).map(|v| v.clamp(0.0, 1.0))
}

// ---- the colour of a light ------------------------------------------------------------

/// The chromaticity (x, y) of a black body at `kelvin` (1667 K to 25,000 K: Kim et al.'s
/// cubic fit to the Planckian locus, within 3e-4 of Planck's law).
pub fn kelvin_xy(kelvin: f32) -> (f32, f32) {
    let t = kelvin.clamp(1667.0, 25_000.0) as f64;
    let (t1, t2, t3) = (1e3 / t, 1e6 / (t * t), 1e9 / (t * t * t));
    let x = if t <= 4000.0 {
        -0.266_123_9 * t3 - 0.234_358_9 * t2 + 0.877_695_6 * t1 + 0.179_910
    } else {
        -3.025_846_9 * t3 + 2.107_037_9 * t2 + 0.222_634_7 * t1 + 0.240_390
    };
    let y = if t <= 2222.0 {
        -1.106_381_4 * x * x * x - 1.348_110_20 * x * x + 2.185_558_32 * x - 0.202_196_83
    } else if t <= 4000.0 {
        -0.954_947_6 * x * x * x - 1.374_185_93 * x * x + 2.091_370_15 * x - 0.167_488_67
    } else {
        3.081_758_0 * x * x * x - 5.873_386_70 * x * x + 3.751_129_97 * x - 0.370_014_83
    };
    (x as f32, y as f32)
}

/// CIE 1960's (u, v), where distance from the locus is measured, and back.
fn xy_to_uv(x: f32, y: f32) -> (f32, f32) {
    let d = -2.0 * x + 12.0 * y + 3.0;
    (4.0 * x / d, 6.0 * y / d)
}

fn uv_to_xy(u: f32, v: f32) -> (f32, f32) {
    let d = 2.0 * u - 8.0 * v + 4.0;
    (3.0 * u / d, 2.0 * v / d)
}

/// A point on the locus and the direction off it towards green (unit, in uv).
fn locus_uv(kelvin: f32) -> ((f32, f32), (f32, f32)) {
    let (x, y) = kelvin_xy(kelvin);
    let p = xy_to_uv(x, y);
    // Along the locus (towards lower temperature), from a little either side in mireds.
    let mired = 1e6 / kelvin;
    let q0 = { let (x, y) = kelvin_xy(1e6 / (mired - 1.0)); xy_to_uv(x, y) };
    let q1 = { let (x, y) = kelvin_xy(1e6 / (mired + 1.0)); xy_to_uv(x, y) };
    let (dx, dy) = (q1.0 - q0.0, q1.1 - q0.1);
    let len = libm::sqrtf(dx * dx + dy * dy).max(1e-12);
    // Turned a quarter: above the locus (larger v) is greener.
    let (nx, ny) = (-dy / len, dx / len);
    let n = if ny >= 0.0 { (nx, ny) } else { (-nx, -ny) };
    (p, n)
}

/// Chromaticity (x, y; luminance 1) as linear sRGB.
pub fn xy_to_linear(x: f32, y: f32) -> [f32; 3] {
    let (xx, yy, zz) = (x / y, 1.0, (1.0 - x - y) / y);
    [
        3.240_454_2 * xx - 1.537_138_5 * yy - 0.498_531_4 * zz,
        -0.969_266 * xx + 1.876_010_8 * yy + 0.041_556 * zz,
        0.055_643_4 * xx - 0.204_025_9 * yy + 1.057_225_2 * zz,
    ]
}

/// Linear sRGB's chromaticity (x, y).
pub fn linear_to_xy(c: [f32; 3]) -> (f32, f32) {
    let x = 0.412_456_4 * c[0] + 0.357_576_1 * c[1] + 0.180_437_5 * c[2];
    let y = 0.212_672_9 * c[0] + 0.715_152_2 * c[1] + 0.072_175 * c[2];
    let z = 0.019_333_9 * c[0] + 0.119_192 * c[1] + 0.950_304_1 * c[2];
    let s = (x + y + z).max(1e-12);
    (x / s, y / s)
}

/// The colour of a light at `kelvin`, `duv` off the locus (positive greener, negative
/// towards magenta; daylight is about +0.003), as linear sRGB with luminance 1.
pub fn white(kelvin: f32, duv: f32) -> [f32; 3] {
    let (p, n) = locus_uv(kelvin);
    let (x, y) = uv_to_xy(p.0 + n.0 * duv, p.1 + n.1 * duv);
    xy_to_linear(x, y)
}

/// Which light a colour is: its temperature (closest point on the locus, in uv) and how far
/// off the locus it lies (Duv). Linear sRGB in; only its chromaticity counts.
pub fn temperature_of(c: [f32; 3]) -> (f32, f32) {
    let (x, y) = linear_to_xy(c);
    let q = xy_to_uv(x, y);
    // Coarse to fine, by mireds (even steps along the locus as the eye spaces them).
    let dist = |m: f32| {
        let (x, y) = kelvin_xy(1e6 / m);
        let p = xy_to_uv(x, y);
        (p.0 - q.0) * (p.0 - q.0) + (p.1 - q.1) * (p.1 - q.1)
    };
    let (mut best, mut step) = (40.0f32, 10.0f32);
    let mut m = 40.0;
    while m <= 600.0 {
        if dist(m) < dist(best) {
            best = m;
        }
        m += step;
    }
    for _ in 0..12 {
        step /= 2.0;
        for cand in [best - step, best + step] {
            if (40.0..=600.0).contains(&cand) && dist(cand) < dist(best) {
                best = cand;
            }
        }
    }
    let k = 1e6 / best;
    let (p, n) = locus_uv(k);
    (k, (q.0 - p.0) * n.0 + (q.1 - p.1) * n.1)
}

/// The gains (each channel, linear light) that make a picture taken in light of `from` (a
/// temperature and Duv) look as if lit by `to`: each channel's white under one over the
/// other's (von Kries' scaling), brightness kept.
pub fn gains(from: (f32, f32), to: (f32, f32)) -> [f32; 3] {
    let (a, b) = (white(from.0, from.1), white(to.0, to.1));
    let g = [b[0] / a[0].max(1e-6), b[1] / a[1].max(1e-6), b[2] / a[2].max(1e-6)];
    let y = luminance(g).max(1e-6);
    g.map(|v| v / y)
}

/// The same for a screen made warmer (or cooler), none of its channels made brighter than
/// they were: the brightest stays at 1.
pub fn screen_gains(from: f32, to: f32) -> [f32; 3] {
    let g = gains((from, 0.0), (to, 0.0));
    let most = g[0].max(g[1]).max(g[2]).max(1e-6);
    g.map(|v| v / most)
}

/// The colour of the light in a picture, as linear sRGB: the "shades of grey" estimate
/// (Finlayson and Trezzi, 2004: each channel's sixth-power mean, so bright surfaces count
/// most, yet not only the brightest), leaving out the near-black and anything clipped.
pub fn light_in(px: &[u32]) -> [f32; 3] {
    let lin = linear_table();
    let step = (px.len() / 200_000).max(1);
    let mut sum = [0.0f64; 3];
    let mut n = 0u32;
    for &p in px.iter().step_by(step) {
        let (r, g, b) = (((p >> 16) & 255) as usize, ((p >> 8) & 255) as usize, (p & 255) as usize);
        let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
        if hi >= 250 || hi < 20 || lo == 0 {
            continue;
        }
        for (s, v) in sum.iter_mut().zip([lin[r], lin[g], lin[b]]) {
            let v = v as f64;
            *s += v * v * v * v * v * v;
        }
        n += 1;
    }
    if n < 100 {
        return [1.0, 1.0, 1.0];
    }
    let c = sum.map(|s| libm::pow(s / n as f64, 1.0 / 6.0) as f32);
    let y = luminance(c).max(1e-6);
    c.map(|v| v / y)
}

// ---- a picture's main colours -------------------------------------------------------------

/// The `k` main colours of a picture (OKLab, with the share of the picture each stands for,
/// largest first): k-means on up to 4096 of its pixels, begun from spread-out picks
/// (k-means++, with a fixed seed: the same picture always gives the same colours).
pub fn palette(px: &[u32], k: usize) -> Vec<([f32; 3], f32)> {
    let lin = linear_table();
    let step = (px.len() / 4096).max(1);
    let pts: Vec<[f32; 3]> = px
        .iter()
        .step_by(step)
        .map(|&p| oklab([lin[((p >> 16) & 255) as usize], lin[((p >> 8) & 255) as usize], lin[(p & 255) as usize]]))
        .collect();
    let k = k.min(pts.len());
    if k == 0 {
        return Vec::new();
    }
    let d2 = |a: &[f32; 3], b: &[f32; 3]| (a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1]) + (a[2] - b[2]) * (a[2] - b[2]);
    // Spread-out starts: each next one picked with a chance growing with its distance from
    // those already picked.
    let mut seed = 0x9E37_79B9u32;
    let mut rand = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    let mut centres = vec![pts[pts.len() / 2]];
    let mut near = vec![f32::MAX; pts.len()];
    while centres.len() < k {
        let c = *centres.last().unwrap();
        let mut total = 0.0;
        for (n, p) in near.iter_mut().zip(&pts) {
            *n = n.min(d2(p, &c));
            total += *n;
        }
        if total <= 0.0 {
            break;
        }
        let mut pick = rand() * total;
        let mut chosen = pts.len() - 1;
        for (i, n) in near.iter().enumerate() {
            pick -= n;
            if pick <= 0.0 {
                chosen = i;
                break;
            }
        }
        centres.push(pts[chosen]);
    }
    let k = centres.len();
    let mut owner = vec![0usize; pts.len()];
    for _ in 0..12 {
        for (o, p) in owner.iter_mut().zip(&pts) {
            *o = (0..k).min_by(|&a, &b| d2(p, &centres[a]).partial_cmp(&d2(p, &centres[b])).unwrap_or(core::cmp::Ordering::Equal)).unwrap_or(0);
        }
        let mut sums = vec![[0.0f32; 4]; k];
        for (o, p) in owner.iter().zip(&pts) {
            for j in 0..3 {
                sums[*o][j] += p[j];
            }
            sums[*o][3] += 1.0;
        }
        for (c, s) in centres.iter_mut().zip(&sums) {
            if s[3] > 0.0 {
                *c = [s[0] / s[3], s[1] / s[3], s[2] / s[3]];
            }
        }
    }
    let mut counts = vec![0usize; k];
    for o in &owner {
        counts[*o] += 1;
    }
    let mut out: Vec<([f32; 3], f32)> = centres.into_iter().zip(counts).filter(|c| c.1 > 0).map(|(c, n)| (c, n as f32 / pts.len() as f32)).collect();
    out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(core::cmp::Ordering::Equal));
    out
}
