//! Holidays and special days by country: the public holidays and the days most people mark
//! (Mother's Day, Halloween), for the country of the town chosen in Settings > Date & time,
//! or the United States's when none is. Worked out from their rules: fixed dates, the nth
//! weekday of a month, days from Easter (Gauss's computus, and the Orthodox Easter from the
//! Julian calendar), and the weekday a holiday moves to when it falls on a weekend where the
//! law says so (the UK's, Australia's and New Zealand's substitute days).
//!
//! Only `core`: the Calendar, the desktop's clock and `tools/mathtest` use it as it is.

use core::sync::atomic::{AtomicU8, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Country {
    Us,
    Ca,
    Mx,
    Gb,
    Ie,
    Fr,
    De,
    Nl,
    Es,
    It,
    Pt,
    Se,
    Fi,
    Pl,
    Gr,
    Au,
    Nz,
    /// Somewhere else: only the new year.
    Other,
}

const ALL: [Country; 18] = [
    Country::Us,
    Country::Ca,
    Country::Mx,
    Country::Gb,
    Country::Ie,
    Country::Fr,
    Country::De,
    Country::Nl,
    Country::Es,
    Country::It,
    Country::Pt,
    Country::Se,
    Country::Fi,
    Country::Pl,
    Country::Gr,
    Country::Au,
    Country::Nz,
    Country::Other,
];

impl Country {
    pub fn name(self) -> &'static str {
        match self {
            Country::Us => "the United States",
            Country::Ca => "Canada",
            Country::Mx => "Mexico",
            Country::Gb => "the United Kingdom",
            Country::Ie => "Ireland",
            Country::Fr => "France",
            Country::De => "Germany",
            Country::Nl => "the Netherlands",
            Country::Es => "Spain",
            Country::It => "Italy",
            Country::Pt => "Portugal",
            Country::Se => "Sweden",
            Country::Fi => "Finland",
            Country::Pl => "Poland",
            Country::Gr => "Greece",
            Country::Au => "Australia",
            Country::Nz => "New Zealand",
            Country::Other => "",
        }
    }
}

/// The country whose holidays are shown.
static COUNTRY: AtomicU8 = AtomicU8::new(Country::Us as u8);

pub fn set_country(c: Country) {
    COUNTRY.store(c as u8, Relaxed);
}

pub fn country() -> Country {
    ALL.get(COUNTRY.load(Relaxed) as usize).copied().unwrap_or(Country::Us)
}

/// 0 Sunday .. 6 Saturday.
pub fn weekday(y: u16, m: u8, d: u8) -> u8 {
    let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y as i32 - 1 } else { y as i32 };
    ((y + y / 4 - y / 100 + y / 400 + t[(m as usize - 1) % 12] + d as i32) % 7) as u8
}

fn days_in(y: u16, m: u8) -> u8 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The day of the month of the nth `wd` (0 Sunday) of month m; n = 5 means the last.
pub fn nth_weekday(y: u16, m: u8, wd: u8, n: u8) -> u8 {
    if n >= 5 {
        let last = days_in(y, m);
        let w = weekday(y, m, last);
        return last - (w + 7 - wd) % 7;
    }
    let first = weekday(y, m, 1);
    1 + (wd + 7 - first) % 7 + 7 * (n - 1)
}

/// Easter Sunday (Gregorian: the Meeus/Jones/Butcher computus).
pub fn easter(y: u16) -> (u8, u8) {
    let y = y as i32;
    let a = y % 19;
    let b = y / 100;
    let c = y % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    (month as u8, day as u8)
}

/// Orthodox Easter Sunday, in the Gregorian calendar (the Julian computus, then the Julian
/// calendar's lag: 13 days from 1900 to 2099).
pub fn orthodox_easter(y: u16) -> (u8, u8) {
    let yy = y as i32;
    let (a, b, c) = (yy % 4, yy % 7, yy % 19);
    let d = (19 * c + 15) % 30;
    let e = (2 * a + 4 * b - d + 34) % 7;
    let month = (d + e + 114) / 31;
    let day = (d + e + 114) % 31 + 1;
    let lag = (yy / 100 - yy / 400 - 2) as i32;
    shift(y, (month as u8, day as u8), lag)
}

/// Days since 1 March of year 0, for counting days across months.
fn serial(y: u16, m: u8, d: u8) -> i32 {
    let (y, m) = if m < 3 { (y as i32 - 1, m as i32 + 12) } else { (y as i32, m as i32) };
    365 * y + y / 4 - y / 100 + y / 400 + (153 * (m - 3) + 2) / 5 + d as i32
}

/// A date `n` days from (m, d) in year y (staying near it: Easter's neighbours).
fn shift(y: u16, (m, d): (u8, u8), n: i32) -> (u8, u8) {
    let target = serial(y, m, d) + n;
    let (mut mm, mut dd) = (1u8, 1u8);
    for month in 1..=12u8 {
        let first = serial(y, month, 1);
        if target >= first && target < first + days_in(y, month) as i32 {
            mm = month;
            dd = (target - first + 1) as u8;
        }
    }
    (mm, dd)
}

/// The holiday or special day on a date in the chosen country.
pub fn holiday(y: u16, m: u8, d: u8) -> Option<&'static str> {
    holiday_in(country(), y, m, d)
}

/// The holiday or special day on a date in country `c`.
pub fn holiday_in(c: Country, y: u16, m: u8, d: u8) -> Option<&'static str> {
    use Country::*;
    let md = (m, d);
    let wd = weekday(y, m, d);
    let nth = |n: u8, w: u8| nth_weekday(y, m, w, n) == d;
    let e = easter(y);
    let after_easter = |n: i32| shift(y, e, n) == md;
    // Substitute days: a holiday on a Saturday or Sunday gives the next free weekday off
    // (the UK's, Australia's and New Zealand's rule).
    let monday_after = |date: (u8, u8)| match weekday(y, date.0, date.1) {
        6 => Some(shift(y, date, 2)),
        0 => Some(shift(y, date, 1)),
        _ => None,
    };
    // Christmas on a Saturday: Monday and Tuesday off; on a Sunday: Tuesday (Boxing Day is
    // the Monday); on a Friday: Boxing Day's Monday.
    let christmas_off = match weekday(y, 12, 25) {
        6 => md == (12, 27),
        0 => md == (12, 27),
        _ => false,
    };
    let boxing_off = match weekday(y, 12, 25) {
        6 => md == (12, 28),
        5 => md == (12, 28),
        _ => false,
    };
    let name = match c {
        Us => match md {
            (1, 1) => "New Year's Day",
            (2, 14) => "Valentine's Day",
            (3, 17) => "St. Patrick's Day",
            (6, 19) => "Juneteenth",
            (7, 4) => "Independence Day",
            (10, 31) => "Halloween",
            (11, 11) => "Veterans Day",
            (12, 24) => "Christmas Eve",
            (12, 25) => "Christmas Day",
            (12, 31) => "New Year's Eve",
            (1, _) if nth(3, 1) => "Martin Luther King Jr. Day",
            (2, _) if nth(3, 1) => "Presidents' Day",
            (5, _) if nth(2, 0) => "Mother's Day",
            (5, _) if nth(5, 1) => "Memorial Day",
            (6, _) if nth(3, 0) => "Father's Day",
            (9, _) if nth(1, 1) => "Labor Day",
            (10, _) if nth(2, 1) => "Columbus Day",
            (11, _) if nth(4, 4) => "Thanksgiving",
            _ if md == e => "Easter",
            _ => return None,
        },
        Ca => match md {
            (1, 1) => "New Year's Day",
            (2, 14) => "Valentine's Day",
            (3, 17) => "St. Patrick's Day",
            (7, 1) => "Canada Day",
            (9, 30) => "National Day for Truth and Reconciliation",
            (10, 31) => "Halloween",
            (11, 11) => "Remembrance Day",
            (12, 24) => "Christmas Eve",
            (12, 25) => "Christmas Day",
            (12, 26) => "Boxing Day",
            (12, 31) => "New Year's Eve",
            (2, _) if nth(3, 1) => "Family Day",
            (5, _) if nth(2, 0) => "Mother's Day",
            // The Monday before 25 May.
            (5, 18..=24) if wd == 1 => "Victoria Day",
            (6, _) if nth(3, 0) => "Father's Day",
            (8, _) if nth(1, 1) => "Civic Holiday",
            (9, _) if nth(1, 1) => "Labour Day",
            (10, _) if nth(2, 1) => "Thanksgiving",
            _ if after_easter(-2) => "Good Friday",
            _ if md == e => "Easter",
            _ if after_easter(1) => "Easter Monday",
            _ => return None,
        },
        Mx => match md {
            (1, 1) => "New Year's Day",
            (5, 1) => "Labour Day",
            (5, 10) => "Mother's Day",
            (9, 16) => "Independence Day",
            (11, 2) => "Day of the Dead",
            (12, 12) => "Our Lady of Guadalupe",
            (12, 24) => "Christmas Eve",
            (12, 25) => "Christmas Day",
            (12, 31) => "New Year's Eve",
            (2, _) if nth(1, 1) => "Constitution Day",
            (3, _) if nth(3, 1) => "Benito Juarez's birthday",
            (11, _) if nth(3, 1) => "Revolution Day",
            _ if after_easter(-3) => "Holy Thursday",
            _ if after_easter(-2) => "Good Friday",
            _ if md == e => "Easter",
            _ => return None,
        },
        Gb => match md {
            (1, 1) => "New Year's Day",
            (2, 14) => "Valentine's Day",
            (10, 31) => "Halloween",
            (11, 5) => "Bonfire Night",
            (12, 24) => "Christmas Eve",
            (12, 25) => "Christmas Day",
            (12, 26) => "Boxing Day",
            (12, 31) => "New Year's Eve",
            (5, _) if nth(1, 1) => "Early May bank holiday",
            (5, _) if nth(5, 1) => "Spring bank holiday",
            (6, _) if nth(3, 0) => "Father's Day",
            (8, _) if nth(5, 1) => "Summer bank holiday",
            (11, _) if nth(2, 0) => "Remembrance Sunday",
            _ if after_easter(-21) => "Mothering Sunday",
            _ if after_easter(-2) => "Good Friday",
            _ if md == e => "Easter",
            _ if after_easter(1) => "Easter Monday",
            _ if monday_after((1, 1)) == Some(md) => "New Year's Day (day off)",
            _ if christmas_off => "Christmas Day (day off)",
            _ if boxing_off => "Boxing Day (day off)",
            _ => return None,
        },
        Ie => match md {
            (1, 1) => "New Year's Day",
            (2, 14) => "Valentine's Day",
            (3, 17) => "St. Patrick's Day",
            (10, 31) => "Halloween",
            (12, 24) => "Christmas Eve",
            (12, 25) => "Christmas Day",
            (12, 26) => "St. Stephen's Day",
            (12, 31) => "New Year's Eve",
            // St. Brigid's Day: the first Monday of February, or 1 February when it's a Friday.
            (2, 1) if wd == 5 => "St. Brigid's Day",
            (2, _) if nth(1, 1) && weekday(y, 2, 1) != 5 => "St. Brigid's Day",
            (5, _) if nth(1, 1) => "May bank holiday",
            (6, _) if nth(1, 1) => "June bank holiday",
            (6, _) if nth(3, 0) => "Father's Day",
            (8, _) if nth(1, 1) => "August bank holiday",
            (10, _) if nth(5, 1) => "October bank holiday",
            _ if after_easter(-21) => "Mother's Day",
            _ if after_easter(-2) => "Good Friday",
            _ if md == e => "Easter",
            _ if after_easter(1) => "Easter Monday",
            _ => return None,
        },
        Fr => {
            // Mother's Day: the last Sunday of May, a week later if that's Pentecost.
            let last = nth_weekday(y, 5, 0, 5);
            let mothers = if shift(y, e, 49) == (5, last) { shift(y, (5, last), 7) } else { (5, last) };
            match md {
                (1, 1) => "New Year's Day",
                (2, 14) => "Valentine's Day",
                (5, 1) => "Labour Day",
                (5, 8) => "Victory in Europe Day",
                (7, 14) => "Bastille Day",
                (8, 15) => "Assumption",
                (11, 1) => "All Saints' Day",
                (11, 11) => "Armistice Day",
                (12, 24) => "Christmas Eve",
                (12, 25) => "Christmas Day",
                (12, 31) => "New Year's Eve",
                (6, _) if nth(3, 0) => "Father's Day",
                _ if md == mothers => "Mother's Day",
                _ if md == e => "Easter",
                _ if after_easter(1) => "Easter Monday",
                _ if after_easter(39) => "Ascension Day",
                _ if after_easter(50) => "Whit Monday",
                _ => return None,
            }
        }
        De => match md {
            (1, 1) => "New Year's Day",
            (2, 14) => "Valentine's Day",
            (5, 1) => "Labour Day",
            (10, 3) => "German Unity Day",
            (10, 31) => "Halloween",
            (12, 24) => "Christmas Eve",
            (12, 25) => "Christmas Day",
            (12, 26) => "Second Day of Christmas",
            (12, 31) => "New Year's Eve",
            (5, _) if nth(2, 0) => "Mother's Day",
            _ if after_easter(-2) => "Good Friday",
            _ if md == e => "Easter",
            _ if after_easter(1) => "Easter Monday",
            _ if after_easter(39) => "Ascension Day and Father's Day",
            _ if after_easter(49) => "Pentecost",
            _ if after_easter(50) => "Whit Monday",
            _ => return None,
        },
        Nl => {
            // King's Day: 27 April, or the 26th when the 27th is a Sunday.
            let kings = if weekday(y, 4, 27) == 0 { (4, 26) } else { (4, 27) };
            match md {
                (1, 1) => "New Year's Day",
                (2, 14) => "Valentine's Day",
                (5, 4) => "Remembrance of the Dead",
                (5, 5) => "Liberation Day",
                (12, 5) => "Sinterklaas",
                (12, 25) => "Christmas Day",
                (12, 26) => "Second Day of Christmas",
                (12, 31) => "New Year's Eve",
                (5, _) if nth(2, 0) => "Mother's Day",
                (6, _) if nth(3, 0) => "Father's Day",
                _ if md == kings => "King's Day",
                _ if after_easter(-2) => "Good Friday",
                _ if md == e => "Easter",
                _ if after_easter(1) => "Easter Monday",
                _ if after_easter(39) => "Ascension Day",
                _ if after_easter(49) => "Pentecost",
                _ if after_easter(50) => "Whit Monday",
                _ => return None,
            }
        }
        Es => match md {
            (1, 1) => "New Year's Day",
            (1, 6) => "Epiphany",
            (2, 14) => "Valentine's Day",
            (5, 1) => "Labour Day",
            (8, 15) => "Assumption",
            (10, 12) => "National Day",
            (11, 1) => "All Saints' Day",
            (12, 6) => "Constitution Day",
            (12, 8) => "Immaculate Conception",
            (12, 24) => "Christmas Eve",
            (12, 25) => "Christmas Day",
            (12, 31) => "New Year's Eve",
            (5, _) if nth(1, 0) => "Mother's Day",
            (3, 19) => "Father's Day",
            _ if after_easter(-3) => "Holy Thursday",
            _ if after_easter(-2) => "Good Friday",
            _ if md == e => "Easter",
            _ => return None,
        },
        It => match md {
            (1, 1) => "New Year's Day",
            (1, 6) => "Epiphany",
            (2, 14) => "Valentine's Day",
            (3, 19) => "Father's Day",
            (4, 25) => "Liberation Day",
            (5, 1) => "Labour Day",
            (6, 2) => "Republic Day",
            (8, 15) => "Ferragosto",
            (11, 1) => "All Saints' Day",
            (12, 8) => "Immaculate Conception",
            (12, 24) => "Christmas Eve",
            (12, 25) => "Christmas Day",
            (12, 26) => "St. Stephen's Day",
            (12, 31) => "New Year's Eve",
            (5, _) if nth(2, 0) => "Mother's Day",
            _ if md == e => "Easter",
            _ if after_easter(1) => "Easter Monday",
            _ => return None,
        },
        Pt => match md {
            (1, 1) => "New Year's Day",
            (2, 14) => "Valentine's Day",
            (3, 19) => "Father's Day",
            (4, 25) => "Freedom Day",
            (5, 1) => "Labour Day",
            (6, 10) => "Portugal Day",
            (8, 15) => "Assumption",
            (10, 5) => "Republic Day",
            (11, 1) => "All Saints' Day",
            (12, 1) => "Restoration of Independence",
            (12, 8) => "Immaculate Conception",
            (12, 24) => "Christmas Eve",
            (12, 25) => "Christmas Day",
            (12, 31) => "New Year's Eve",
            (5, _) if nth(1, 0) => "Mother's Day",
            _ if after_easter(-47) => "Carnival",
            _ if after_easter(-2) => "Good Friday",
            _ if md == e => "Easter",
            _ if after_easter(60) => "Corpus Christi",
            _ => return None,
        },
        Se | Fi => {
            // Midsummer Eve: the Friday from 19 to 25 June; All Saints' Day: the Saturday
            // from 31 October to 6 November.
            let midsummer = m == 6 && (19..=25).contains(&d) && wd == 5;
            let all_saints = ((m == 10 && d == 31) || (m == 11 && d <= 6)) && wd == 6;
            match md {
                (1, 1) => "New Year's Day",
                (1, 6) => "Epiphany",
                (2, 14) => "Valentine's Day",
                (5, 1) => "May Day",
                (6, 6) if c == Se => "National Day",
                (12, 6) if c == Fi => "Independence Day",
                (12, 24) => "Christmas Eve",
                (12, 25) => "Christmas Day",
                (12, 26) => "Boxing Day",
                (12, 31) => "New Year's Eve",
                (5, _) if c == Se && nth(5, 0) => "Mother's Day",
                (5, _) if c == Fi && nth(2, 0) => "Mother's Day",
                (11, _) if nth(2, 0) => "Father's Day",
                _ if midsummer => "Midsummer Eve",
                _ if all_saints => "All Saints' Day",
                _ if after_easter(-2) => "Good Friday",
                _ if md == e => "Easter",
                _ if after_easter(1) => "Easter Monday",
                _ if after_easter(39) => "Ascension Day",
                _ => return None,
            }
        }
        Pl => match md {
            (1, 1) => "New Year's Day",
            (1, 6) => "Epiphany",
            (2, 14) => "Valentine's Day",
            (5, 1) => "Labour Day",
            (5, 3) => "Constitution Day",
            (5, 26) => "Mother's Day",
            (6, 23) => "Father's Day",
            (8, 15) => "Assumption",
            (11, 1) => "All Saints' Day",
            (11, 11) => "Independence Day",
            (12, 24) => "Christmas Eve",
            (12, 25) => "Christmas Day",
            (12, 26) => "Second Day of Christmas",
            (12, 31) => "New Year's Eve",
            _ if md == e => "Easter",
            _ if after_easter(1) => "Easter Monday",
            _ if after_easter(60) => "Corpus Christi",
            _ => return None,
        },
        Gr => {
            let oe = orthodox_easter(y);
            let from_oe = |n: i32| shift(y, oe, n) == md;
            match md {
                (1, 1) => "New Year's Day",
                (1, 6) => "Epiphany",
                (3, 25) => "Independence Day",
                (5, 1) => "Labour Day",
                (8, 15) => "Assumption",
                (10, 28) => "Ohi Day",
                (12, 25) => "Christmas Day",
                (12, 26) => "Second Day of Christmas",
                (12, 31) => "New Year's Eve",
                (5, _) if nth(2, 0) => "Mother's Day",
                _ if from_oe(-48) => "Clean Monday",
                _ if from_oe(-2) => "Good Friday",
                _ if md == oe => "Easter",
                _ if from_oe(1) => "Easter Monday",
                _ if from_oe(50) => "Whit Monday",
                _ => return None,
            }
        }
        Au => match md {
            (1, 1) => "New Year's Day",
            (1, 26) => "Australia Day",
            (2, 14) => "Valentine's Day",
            (4, 25) => "Anzac Day",
            (12, 24) => "Christmas Eve",
            (12, 25) => "Christmas Day",
            (12, 26) => "Boxing Day",
            (12, 31) => "New Year's Eve",
            (5, _) if nth(2, 0) => "Mother's Day",
            (6, _) if nth(2, 1) => "King's Birthday",
            (9, _) if nth(1, 0) => "Father's Day",
            _ if after_easter(-2) => "Good Friday",
            _ if after_easter(-1) => "Easter Saturday",
            _ if md == e => "Easter",
            _ if after_easter(1) => "Easter Monday",
            _ if monday_after((1, 1)) == Some(md) => "New Year's Day (day off)",
            _ if monday_after((1, 26)) == Some(md) => "Australia Day (day off)",
            _ if christmas_off => "Christmas Day (day off)",
            _ if boxing_off => "Boxing Day (day off)",
            _ => return None,
        },
        Nz => match md {
            (1, 1) => "New Year's Day",
            (1, 2) => "Day after New Year's Day",
            (2, 6) => "Waitangi Day",
            (4, 25) => "Anzac Day",
            (12, 24) => "Christmas Eve",
            (12, 25) => "Christmas Day",
            (12, 26) => "Boxing Day",
            (12, 31) => "New Year's Eve",
            (5, _) if nth(2, 0) => "Mother's Day",
            (6, _) if nth(1, 1) => "King's Birthday",
            (9, _) if nth(1, 0) => "Father's Day",
            (10, _) if nth(4, 1) => "Labour Day",
            _ if after_easter(-2) => "Good Friday",
            _ if md == e => "Easter",
            _ if after_easter(1) => "Easter Monday",
            _ if christmas_off => "Christmas Day (day off)",
            _ if boxing_off => "Boxing Day (day off)",
            _ => return None,
        },
        Other => match md {
            (1, 1) => "New Year's Day",
            (12, 31) => "New Year's Eve",
            _ => return None,
        },
    };
    Some(name)
}
