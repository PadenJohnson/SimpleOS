//! Towns to say where the computer is (Settings > Date & time), for the sun and moon
//! (`math::sun`): each with its latitude and longitude (degrees, north and east positive),
//! its standard time's offset from UTC (minutes) and its daylight saving rule. Offline: no
//! looking anything up. US state capitals and big cities first (Solon's clock follows US
//! daylight saving), then Canada and Mexico, Europe and Africa, Asia and Oceania, South
//! America.

/// When a town's clocks go forward.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dst {
    None,
    /// The US and Canada: the second Sunday of March to the first Sunday of November.
    Us,
    /// The European Union and the UK: the last Sunday of March to the last of October.
    Eu,
    /// South-east Australia: the first Sunday of October to the first of April.
    Au,
    /// New Zealand: the last Sunday of September to the first of April.
    Nz,
}

pub struct Place {
    pub name: &'static str,
    pub region: u8,
    pub lat: f32,
    pub lon: f32,
    pub utc: i16,
    pub dst: Dst,
}

/// The regions the list is cut into (one drop-down each, short enough for small screens).
pub const REGIONS: [&str; 7] = ["US Eastern", "US Central", "US Mountain, Pacific, Alaska, Hawaii", "Canada and Mexico", "Europe and Africa", "Asia and Oceania", "South America"];

const fn p(name: &'static str, region: u8, lat: f32, lon: f32, utc: i16, dst: Dst) -> Place {
    Place { name, region, lat, lon, utc, dst }
}

use Dst::*;

pub const PLACES: &[Place] = &[
    // US Eastern
    p("Albany, NY", 0, 42.653, -73.757, -300, Us),
    p("Annapolis, MD", 0, 38.978, -76.492, -300, Us),
    p("Atlanta, GA", 0, 33.749, -84.388, -300, Us),
    p("Augusta, ME", 0, 44.310, -69.780, -300, Us),
    p("Boston, MA", 0, 42.360, -71.059, -300, Us),
    p("Buffalo, NY", 0, 42.886, -78.878, -300, Us),
    p("Charleston, WV", 0, 38.350, -81.633, -300, Us),
    p("Charlotte, NC", 0, 35.227, -80.843, -300, Us),
    p("Cleveland, OH", 0, 41.499, -81.694, -300, Us),
    p("Columbia, SC", 0, 34.000, -81.035, -300, Us),
    p("Columbus, OH", 0, 39.961, -82.999, -300, Us),
    p("Concord, NH", 0, 43.208, -71.538, -300, Us),
    p("Detroit, MI", 0, 42.331, -83.046, -300, Us),
    p("Dover, DE", 0, 39.158, -75.524, -300, Us),
    p("Frankfort, KY", 0, 38.200, -84.873, -300, Us),
    p("Harrisburg, PA", 0, 40.264, -76.884, -300, Us),
    p("Hartford, CT", 0, 41.764, -72.682, -300, Us),
    p("Indianapolis, IN", 0, 39.768, -86.158, -300, Us),
    p("Lansing, MI", 0, 42.733, -84.555, -300, Us),
    p("Miami, FL", 0, 25.762, -80.192, -300, Us),
    p("Montpelier, VT", 0, 44.260, -72.575, -300, Us),
    p("New York, NY", 0, 40.713, -74.006, -300, Us),
    p("Orlando, FL", 0, 28.538, -81.379, -300, Us),
    p("Philadelphia, PA", 0, 39.953, -75.165, -300, Us),
    p("Pittsburgh, PA", 0, 40.441, -79.996, -300, Us),
    p("Providence, RI", 0, 41.824, -71.413, -300, Us),
    p("Raleigh, NC", 0, 35.780, -78.639, -300, Us),
    p("Richmond, VA", 0, 37.541, -77.436, -300, Us),
    p("Tallahassee, FL", 0, 30.438, -84.281, -300, Us),
    p("Tampa, FL", 0, 27.951, -82.457, -300, Us),
    p("Trenton, NJ", 0, 40.221, -74.756, -300, Us),
    p("Washington, DC", 0, 38.907, -77.037, -300, Us),
    // US Central
    p("Austin, TX", 1, 30.267, -97.743, -360, Us),
    p("Baton Rouge, LA", 1, 30.451, -91.187, -360, Us),
    p("Bismarck, ND", 1, 46.808, -100.784, -360, Us),
    p("Chicago, IL", 1, 41.878, -87.630, -360, Us),
    p("Dallas, TX", 1, 32.777, -96.797, -360, Us),
    p("Des Moines, IA", 1, 41.587, -93.625, -360, Us),
    p("Houston, TX", 1, 29.760, -95.370, -360, Us),
    p("Jackson, MS", 1, 32.299, -90.185, -360, Us),
    p("Jefferson City, MO", 1, 38.577, -92.173, -360, Us),
    p("Kansas City, MO", 1, 39.100, -94.579, -360, Us),
    p("Lincoln, NE", 1, 40.814, -96.703, -360, Us),
    p("Little Rock, AR", 1, 34.746, -92.290, -360, Us),
    p("Madison, WI", 1, 43.073, -89.401, -360, Us),
    p("Minneapolis, MN", 1, 44.978, -93.265, -360, Us),
    p("Montgomery, AL", 1, 32.377, -86.300, -360, Us),
    p("Nashville, TN", 1, 36.163, -86.781, -360, Us),
    p("New Orleans, LA", 1, 29.951, -90.072, -360, Us),
    p("Oklahoma City, OK", 1, 35.468, -97.516, -360, Us),
    p("Pierre, SD", 1, 44.368, -100.351, -360, Us),
    p("Saint Paul, MN", 1, 44.954, -93.090, -360, Us),
    p("San Antonio, TX", 1, 29.424, -98.494, -360, Us),
    p("Springfield, IL", 1, 39.798, -89.644, -360, Us),
    p("St. Louis, MO", 1, 38.627, -90.199, -360, Us),
    p("Topeka, KS", 1, 39.049, -95.678, -360, Us),
    // US Mountain, Pacific, Alaska, Hawaii
    p("Anchorage, AK", 2, 61.218, -149.900, -540, Us),
    p("Boise, ID", 2, 43.615, -116.202, -420, Us),
    p("Carson City, NV", 2, 39.164, -119.767, -480, Us),
    p("Cheyenne, WY", 2, 41.140, -104.820, -420, Us),
    p("Denver, CO", 2, 39.739, -104.990, -420, Us),
    p("Helena, MT", 2, 46.589, -112.039, -420, Us),
    p("Honolulu, HI", 2, 21.307, -157.858, -600, None),
    p("Juneau, AK", 2, 58.302, -134.420, -540, Us),
    p("Las Vegas, NV", 2, 36.170, -115.140, -480, Us),
    p("Los Angeles, CA", 2, 34.052, -118.244, -480, Us),
    p("Olympia, WA", 2, 47.038, -122.900, -480, Us),
    p("Phoenix, AZ", 2, 33.448, -112.074, -420, None),
    p("Portland, OR", 2, 45.515, -122.679, -480, Us),
    p("Sacramento, CA", 2, 38.582, -121.494, -480, Us),
    p("Salem, OR", 2, 44.943, -123.035, -480, Us),
    p("Salt Lake City, UT", 2, 40.761, -111.891, -420, Us),
    p("San Diego, CA", 2, 32.716, -117.161, -480, Us),
    p("San Francisco, CA", 2, 37.775, -122.419, -480, Us),
    p("Santa Fe, NM", 2, 35.687, -105.938, -420, Us),
    p("Seattle, WA", 2, 47.606, -122.332, -480, Us),
    // Canada and Mexico
    p("Calgary", 3, 51.045, -114.057, -420, Us),
    p("Halifax", 3, 44.649, -63.575, -240, Us),
    p("Mexico City", 3, 19.433, -99.133, -360, None),
    p("Montreal", 3, 45.502, -73.567, -300, Us),
    p("Ottawa", 3, 45.421, -75.697, -300, Us),
    p("Toronto", 3, 43.653, -79.383, -300, Us),
    p("Vancouver", 3, 49.283, -123.121, -480, Us),
    p("Winnipeg", 3, 49.895, -97.138, -360, Us),
    // Europe and Africa
    p("Amsterdam", 4, 52.368, 4.904, 60, Eu),
    p("Athens", 4, 37.984, 23.728, 120, Eu),
    p("Berlin", 4, 52.520, 13.405, 60, Eu),
    p("Dublin", 4, 53.350, -6.260, 0, Eu),
    p("Helsinki", 4, 60.170, 24.938, 120, Eu),
    p("Istanbul", 4, 41.008, 28.978, 180, None),
    p("Johannesburg", 4, -26.204, 28.047, 120, None),
    p("Kyiv", 4, 50.450, 30.523, 120, Eu),
    p("Lagos", 4, 6.524, 3.379, 60, None),
    p("Lisbon", 4, 38.722, -9.139, 0, Eu),
    p("London", 4, 51.507, -0.128, 0, Eu),
    p("Madrid", 4, 40.417, -3.704, 60, Eu),
    p("Moscow", 4, 55.756, 37.617, 180, None),
    p("Nairobi", 4, -1.292, 36.822, 180, None),
    p("Paris", 4, 48.857, 2.352, 60, Eu),
    p("Reykjavik", 4, 64.147, -21.942, 0, None),
    p("Rome", 4, 41.903, 12.496, 60, Eu),
    p("Stockholm", 4, 59.329, 18.069, 60, Eu),
    p("Warsaw", 4, 52.230, 21.012, 60, Eu),
    // Asia and Oceania
    p("Auckland", 5, -36.849, 174.763, 720, Nz),
    p("Beijing", 5, 39.904, 116.407, 480, None),
    p("Brisbane", 5, -27.470, 153.026, 600, None),
    p("Delhi", 5, 28.614, 77.209, 330, None),
    p("Dubai", 5, 25.205, 55.271, 240, None),
    p("Hong Kong", 5, 22.320, 114.169, 480, None),
    p("Manila", 5, 14.600, 120.984, 480, None),
    p("Melbourne", 5, -37.814, 144.963, 600, Au),
    p("Mumbai", 5, 19.076, 72.878, 330, None),
    p("Perth", 5, -31.950, 115.860, 480, None),
    p("Seoul", 5, 37.567, 126.978, 540, None),
    p("Singapore", 5, 1.352, 103.820, 480, None),
    p("Sydney", 5, -33.869, 151.209, 600, Au),
    p("Tokyo", 5, 35.676, 139.650, 540, None),
    // South America
    p("Bogota", 6, 4.711, -74.072, -300, None),
    p("Buenos Aires", 6, -34.604, -58.382, -180, None),
    p("Lima", 6, -12.046, -77.043, -300, None),
    p("Santiago", 6, -33.449, -70.669, -240, None),
    p("Sao Paulo", 6, -23.551, -46.633, -180, None),
];

/// The day of the month of the `n`th (1-based) Sunday of a month, or its last (n = 0).
fn sunday(y: u16, m: u8, n: u8) -> u8 {
    let first = 1 + (7 - crate::settings::weekday(y, m, 1) as u8) % 7;
    if n > 0 {
        return first + 7 * (n - 1);
    }
    let days = crate::settings::days_in_month(y, m);
    let mut d = first;
    while d + 7 <= days {
        d += 7;
    }
    d
}

/// Whether the town's clocks are forward on this date (the day's middle).
pub fn in_dst(rule: Dst, y: u16, m: u8, d: u8) -> bool {
    match rule {
        Dst::None => false,
        Dst::Us => crate::calendar::us_dst(y, m, d, 12, false),
        Dst::Eu => match m {
            4..=9 => true,
            3 => d >= sunday(y, 3, 0),
            10 => d < sunday(y, 10, 0),
            _ => false,
        },
        Dst::Au => match m {
            11 | 12 | 1 | 2 | 3 => true,
            10 => d >= sunday(y, 10, 1),
            4 => d < sunday(y, 4, 1),
            _ => false,
        },
        Dst::Nz => match m {
            10..=12 | 1..=3 => true,
            9 => d >= sunday(y, 9, 0),
            4 => d < sunday(y, 4, 1),
            _ => false,
        },
    }
}

/// The town's clock's offset from UTC on this date (minutes).
pub fn offset(pl: &Place, y: u16, m: u8, d: u8) -> i32 {
    pl.utc as i32 + if in_dst(pl.dst, y, m, d) { 60 } else { 0 }
}

/// The town chosen (`Settings::place`: 0 none, else its number in PLACES plus one).
pub fn chosen(n: u16) -> Option<&'static Place> {
    PLACES.get((n as usize).checked_sub(1)?)
}

/// The country whose holidays a town keeps (`holidays.rs`; 0: no town, the United States).
pub fn country(n: u16) -> crate::holidays::Country {
    use crate::holidays::Country::*;
    let Some(pl) = chosen(n) else { return Us };
    // The US towns are named with their state ("Albany, NY").
    if pl.name.contains(", ") {
        return Us;
    }
    match pl.name {
        "Calgary" | "Halifax" | "Montreal" | "Ottawa" | "Toronto" | "Vancouver" | "Winnipeg" => Ca,
        "Mexico City" => Mx,
        "London" => Gb,
        "Dublin" => Ie,
        "Paris" => Fr,
        "Berlin" => De,
        "Amsterdam" => Nl,
        "Madrid" => Es,
        "Rome" => It,
        "Lisbon" => Pt,
        "Stockholm" => Se,
        "Helsinki" => Fi,
        "Warsaw" => Pl,
        "Athens" => Gr,
        "Sydney" | "Melbourne" | "Brisbane" | "Perth" => Au,
        "Auckland" => Nz,
        _ => Other,
    }
}

/// A day's sunrise and sunset (and twilight), in minutes after the town's midnight on its
/// clock; and the moon at that day's middle.
pub struct SunToday {
    pub sun: crate::math::sun::SunDay,
    pub moon: crate::math::sun::Moon,
}

/// The sun and moon for the town on a date, in the town's clock time.
pub fn today(pl: &Place, y: u16, m: u8, d: u8) -> SunToday {
    use crate::math::sun;
    let off = offset(pl, y, m, d) as f64;
    let mut s = sun::sun_day(y as i32, m as u32, d as u32, pl.lat as f64, pl.lon as f64);
    let shift = |v: Option<f64>| v.map(|t| t + off);
    s = sun::SunDay { rise: shift(s.rise), set: shift(s.set), noon: s.noon + off, dawn: shift(s.dawn), dusk: shift(s.dusk), up_all_day: s.up_all_day };
    let moon = sun::moon(sun::julian_day(y as i32, m as u32, d as u32, 720.0 - off));
    SunToday { sun: s, moon }
}

/// Which of the moon's four phases (0 new, 1 first quarter, 2 full, 3 last quarter) falls
/// on this date, on a clock `off` minutes from UTC.
#[allow(dead_code)] // (the separate apps use it)
pub fn moon_event(y: u16, m: u8, d: u8, off: i32) -> Option<u8> {
    use crate::math::sun::{julian_day, moon};
    let start = julian_day(y as i32, m as u32, d as u32, -(off as f64));
    let (a, b) = (moon(start).elongation, moon(start + 1.0).elongation);
    // The elongation grows about 12 degrees a day: a quarter is crossed when it passes a
    // multiple of 90 between the day's start and end.
    let b = if b < a { b + 360.0 } else { b };
    (0..5u8).find(|&k| {
        let q = k as f64 * 90.0;
        a < q && q <= b
    })
    .map(|k| k % 4)
}

/// Minutes after midnight as the clock shows them ("7:04 AM").
pub fn clock(s: &crate::settings::Settings, minutes: f64) -> alloc::string::String {
    let t = (libm::round(minutes) as i64).rem_euclid(1440);
    s.clock_text((t / 60) as u8, (t % 60) as u8)
}

/// "Sunrise 7:04 AM, sunset 4:32 PM" (or the midnight sun, or the polar night).
pub fn sun_line(s: &crate::settings::Settings, t: &SunToday) -> alloc::string::String {
    match (t.sun.rise, t.sun.set) {
        (Some(r), Some(e)) => alloc::format!("Sunrise {}, sunset {}", clock(s, r), clock(s, e)),
        _ if t.sun.up_all_day => alloc::string::String::from("The sun stays up all day"),
        _ => alloc::string::String::from("The sun doesn't rise today"),
    }
}

/// "Waxing crescent moon, 12% lit".
pub fn moon_line(t: &SunToday) -> alloc::string::String {
    alloc::format!("{}, {}% lit", t.moon.name(), libm::round(t.moon.lit * 100.0) as u32)
}
