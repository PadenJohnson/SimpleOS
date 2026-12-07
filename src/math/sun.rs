//! The sun and the moon from a date and a place, offline: sunrise, sunset, solar noon and
//! the civil twilight around them (NOAA's solar calculator: the sun's apparent longitude,
//! declination and the equation of time, a sunrise at the sun's centre 0.833 degrees below
//! the horizon, once refined at the event's own time), and the moon's phase (the angle
//! between it and the sun from Meeus's main terms, the part of it lit, the next new and full
//! moon). Within a minute or two of PyEphem for sunrise and sunset, a percent for the part
//! lit (`tools/mathtest`).
//!
//! Times are minutes after midnight UTC of the day asked about (they can fall outside
//! 0..1440: an evening sunset west of Greenwich is past midnight UTC); latitude north and
//! longitude east are positive.

use libm::{acos, asin, cos, sin, tan};

const RAD: f64 = core::f64::consts::PI / 180.0;

/// `x` brought into 0..360.
fn wrap(x: f64) -> f64 {
    x - 360.0 * libm::floor(x / 360.0)
}

/// The Julian day of a date (Gregorian) at `minutes` after midnight UTC.
pub fn julian_day(y: i32, m: u32, d: u32, minutes: f64) -> f64 {
    let (y, m) = if m <= 2 { (y - 1, m + 12) } else { (y, m) };
    let a = y.div_euclid(100);
    let b = 2 - a + a.div_euclid(4);
    libm::floor(365.25 * (y + 4716) as f64) + libm::floor(30.6001 * (m + 1) as f64) + d as f64 + b as f64 - 1524.5 + minutes / 1440.0
}

/// The sun's declination (degrees) and the equation of time (minutes) at Julian day `jd`.
pub fn sun_position(jd: f64) -> (f64, f64) {
    let t = (jd - 2_451_545.0) / 36_525.0;
    let l0 = wrap(280.466_46 + t * (36_000.769_83 + t * 0.000_303_2));
    let m = 357.529_11 + t * (35_999.050_29 - 0.000_153_7 * t);
    let e = 0.016_708_634 - t * (0.000_042_037 + 0.000_000_126_7 * t);
    let c = sin(m * RAD) * (1.914_602 - t * (0.004_817 + 0.000_014 * t)) + sin(2.0 * m * RAD) * (0.019_993 - 0.000_101 * t) + sin(3.0 * m * RAD) * 0.000_289;
    let omega = 125.04 - 1934.136 * t;
    let lambda = l0 + c - 0.005_69 - 0.004_78 * sin(omega * RAD);
    let eps0 = 23.0 + (26.0 + (21.448 - t * (46.815 + t * (0.000_59 - t * 0.001_813))) / 60.0) / 60.0;
    let eps = eps0 + 0.002_56 * cos(omega * RAD);
    let decl = asin(sin(eps * RAD) * sin(lambda * RAD)) / RAD;
    let y = tan(eps * RAD / 2.0) * tan(eps * RAD / 2.0);
    let (l0r, mr) = (l0 * RAD, m * RAD);
    let eot = y * sin(2.0 * l0r) - 2.0 * e * sin(mr) + 4.0 * e * y * sin(mr) * cos(2.0 * l0r) - 0.5 * y * y * sin(4.0 * l0r) - 1.25 * e * e * sin(2.0 * mr);
    (decl, 4.0 * eot / RAD)
}

/// A day's sun: minutes after midnight UTC (None when the sun doesn't cross that height:
/// summer's midnight sun or winter's polar night, which `up_all_day` tells apart).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunDay {
    pub rise: Option<f64>,
    pub set: Option<f64>,
    pub noon: f64,
    /// Civil twilight: the sun 6 degrees below the horizon.
    pub dawn: Option<f64>,
    pub dusk: Option<f64>,
    pub up_all_day: bool,
}

/// When the sun is at `zenith` degrees from overhead, morning (-1) or evening (1), on that
/// day: refined once at the event's own time.
fn event(y: i32, m: u32, d: u32, lat: f64, lon: f64, zenith: f64, side: f64) -> Option<f64> {
    let mut at = 720.0 - 4.0 * lon;
    for _ in 0..2 {
        let (decl, eot) = sun_position(julian_day(y, m, d, at));
        let c = (cos(zenith * RAD) - sin(lat * RAD) * sin(decl * RAD)) / (cos(lat * RAD) * cos(decl * RAD));
        if !(-1.0..=1.0).contains(&c) {
            return None;
        }
        let ha = acos(c) / RAD;
        at = 720.0 - 4.0 * lon - eot + side * 4.0 * ha;
    }
    Some(at)
}

/// Sunrise, sunset, solar noon and civil twilight on a date at a place.
pub fn sun_day(y: i32, m: u32, d: u32, lat: f64, lon: f64) -> SunDay {
    let (decl, eot) = sun_position(julian_day(y, m, d, 720.0 - 4.0 * lon));
    let rise = event(y, m, d, lat, lon, 90.833, -1.0);
    let set = event(y, m, d, lat, lon, 90.833, 1.0);
    // No sunrise: up all day if the sun at noon is above the horizon.
    let up_all_day = rise.is_none() && lat * decl > 0.0;
    SunDay { rise, set, noon: 720.0 - 4.0 * lon - eot, dawn: event(y, m, d, lat, lon, 96.0, -1.0), dusk: event(y, m, d, lat, lon, 96.0, 1.0), up_all_day }
}

/// The moon's phase at Julian day `jd`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moon {
    /// The angle from the sun to the moon along the sky, 0..360 (0 new, 180 full).
    pub elongation: f64,
    /// The part of it lit, 0..=1.
    pub lit: f64,
    /// Growing (from new to full).
    pub waxing: bool,
}

impl Moon {
    /// "New moon", "Waxing crescent", ... "Waning crescent".
    pub fn name(&self) -> &'static str {
        match self.elongation {
            e if !(10.0..350.0).contains(&e) => "New moon",
            e if e < 80.0 => "Waxing crescent",
            e if e < 100.0 => "First quarter",
            e if e < 170.0 => "Waxing gibbous",
            e if e < 190.0 => "Full moon",
            e if e < 260.0 => "Waning gibbous",
            e if e < 280.0 => "Last quarter",
            _ => "Waning crescent",
        }
    }
}

/// The moon's mean elongation and anomalies (degrees) at Julian day `jd` (Meeus, ch. 47).
fn moon_args(jd: f64) -> (f64, f64, f64) {
    let t = (jd - 2_451_545.0) / 36_525.0;
    let d = 297.850_192_1 + t * (445_267.111_403_4 + t * (-0.001_881_9 + t / 545_868.0));
    let m = 357.529_109_2 + t * (35_999.050_290_9 - t * 0.000_153_6);
    let mp = 134.963_396_4 + t * (477_198.867_505_5 + t * (0.008_741_4 + t / 69_699.0));
    (d, m, mp)
}

/// The moon's phase (Meeus, ch. 48: the phase angle from the main terms).
pub fn moon(jd: f64) -> Moon {
    let (d, m, mp) = moon_args(jd);
    let r = |x: f64| x * RAD;
    // The true elongation, with the moon's biggest wobbles (evection, the equation of the
    // centre and the variation; the sun's own).
    let elong = wrap(d + 6.289 * sin(r(mp)) - 2.100 * sin(r(m)) + 1.274 * sin(r(2.0 * d - mp)) + 0.658 * sin(r(2.0 * d)) + 0.214 * sin(r(2.0 * mp)) + 0.110 * sin(r(d)));
    let lit = (1.0 - cos(r(elong))) / 2.0;
    Moon { elongation: elong, lit, waxing: elong < 180.0 }
}

/// The next time from `jd` the moon is at `elongation` degrees from the sun (0: new moon,
/// 180: full), as a Julian day: within the hour.
pub fn next_phase(jd: f64, elongation: f64) -> f64 {
    const MONTH: f64 = 29.530_588_853;
    let ahead = |t: f64| wrap(elongation - moon(t).elongation);
    let mut t = jd + ahead(jd) / 360.0 * MONTH;
    // Newton steps on the elongation (it grows about 12.2 degrees a day).
    for _ in 0..8 {
        let mut a = ahead(t);
        if a > 180.0 {
            a -= 360.0;
        }
        if a.abs() < 0.01 {
            break;
        }
        t += a / 360.0 * MONTH;
    }
    if t < jd {
        t += MONTH;
    }
    t
}

/// A Julian day as (year, month, day, minutes after midnight UTC).
pub fn calendar_date(jd: f64) -> (i32, u32, u32, f64) {
    let z = libm::floor(jd + 0.5);
    let f = jd + 0.5 - z;
    let alpha = libm::floor((z - 1_867_216.25) / 36_524.25);
    let a = z + 1.0 + alpha - libm::floor(alpha / 4.0);
    let b = a + 1524.0;
    let c = libm::floor((b - 122.1) / 365.25);
    let d = libm::floor(365.25 * c);
    let e = libm::floor((b - d) / 30.6001);
    let day = (b - d - libm::floor(30.6001 * e)) as u32;
    let month = if e < 14.0 { e - 1.0 } else { e - 13.0 } as u32;
    let year = if month > 2 { c - 4716.0 } else { c - 4715.0 } as i32;
    (year, month, day, f * 1440.0)
}
