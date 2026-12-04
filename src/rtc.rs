//! The wall clock: a PC's CMOS real-time clock. 64-bit ARM computers have no CMOS clock (the
//! Raspberry Pi 4 has no clock at all): there the time is the date the UEFI firmware gave at
//! start-up (through Limine), carried forward by the processor's counter, and setting it only
//! lasts until the computer is turned off.

#[cfg(target_arch = "x86_64")]
use crate::port::Port;

/// 64-bit ARM: the clock in seconds since 1970 at the moment the counter read 0, local time.
#[cfg(target_arch = "aarch64")]
static ARM_BASE: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(0);

/// 64-bit ARM: start the clock from the firmware's date (seconds since 1970).
#[cfg(target_arch = "aarch64")]
pub fn start(unix_seconds: u64) {
    ARM_BASE.store(unix_seconds as i64 - (crate::cpu::now_us() / 1_000_000) as i64, core::sync::atomic::Ordering::Relaxed);
}

/// 64-bit ARM: the clock now, seconds since 1970.
#[cfg(target_arch = "aarch64")]
fn arm_now() -> i64 {
    ARM_BASE.load(core::sync::atomic::Ordering::Relaxed) + (crate::cpu::now_us() / 1_000_000) as i64
}

/// Days since 1970 -> (year, month, day).
#[cfg(target_arch = "aarch64")]
fn civil(days: i64) -> (u16, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y.clamp(1970, 9999) as u16, m, d)
}

#[cfg(target_arch = "aarch64")]
fn set_seconds(y: u16, mo: u8, d: u8, h: u8, mi: u8, sec: u8) {
    let days = crate::calendar::day_number(y, mo, d) - crate::calendar::day_number(1970, 1, 1);
    let t = days * 86_400 + h as i64 * 3600 + mi as i64 * 60 + sec as i64;
    ARM_BASE.store(t - (crate::cpu::now_us() / 1_000_000) as i64, core::sync::atomic::Ordering::Relaxed);
    kprintln!("rtc: set to {:04}-{:02}-{:02} {:02}:{:02}", y, mo, d, h, mi);
}

/// Current (hour, minute, second), 24-hour clock.
#[cfg(target_arch = "aarch64")]
pub fn time() -> (u8, u8, u8) {
    let s = arm_now().rem_euclid(86_400);
    ((s / 3600) as u8, (s / 60 % 60) as u8, (s % 60) as u8)
}

/// Current (year, month, day).
#[cfg(target_arch = "aarch64")]
pub fn date() -> (u16, u8, u8) {
    civil(arm_now().div_euclid(86_400))
}

#[cfg(target_arch = "x86_64")]
fn read(reg: u8) -> u8 {
    unsafe {
        Port::<u8>::new(0x70).write(reg);
        Port::<u8>::new(0x71).read()
    }
}

#[cfg(target_arch = "x86_64")]
fn bcd(v: u8) -> u8 {
    (v & 0x0F) + (v >> 4) * 10
}

#[cfg(target_arch = "x86_64")]
fn write(reg: u8, v: u8) {
    unsafe {
        Port::<u8>::new(0x70).write(reg);
        Port::<u8>::new(0x71).write(v);
    }
}

/// Set the hardware clock (local time; seconds become 0). Keeps whatever format
/// (BCD or binary, 12- or 24-hour) the clock already uses, since other systems on
/// the PC (e.g. Windows) read it too.
pub fn set(y: u16, mo: u8, d: u8, h: u8, mi: u8) {
    set_seconds(y, mo, d, h, mi, 0);
}

/// Move the clock by whole hours, keeping minutes and seconds (daylight saving time).
pub fn shift_hours(delta: i32) {
    let (y, mo, d) = date();
    let (h, mi, s) = time();
    let mut day = crate::calendar::day_number(y, mo, d);
    let mut hour = h as i32 + delta;
    while hour < 0 {
        hour += 24;
        day -= 1;
    }
    while hour >= 24 {
        hour -= 24;
        day += 1;
    }
    // Back from a day number to a date: step from the current date (a day either way).
    let (ny, nm, nd) = if day < crate::calendar::day_number(y, mo, d) {
        if d > 1 { (y, mo, d - 1) } else if mo > 1 { (y, mo - 1, crate::settings::days_in_month(y, mo - 1)) } else { (y - 1, 12, 31) }
    } else if day > crate::calendar::day_number(y, mo, d) {
        if d < crate::settings::days_in_month(y, mo) { (y, mo, d + 1) } else if mo < 12 { (y, mo + 1, 1) } else { (y + 1, 1, 1) }
    } else {
        (y, mo, d)
    };
    set_seconds(ny, nm, nd, hour as u8, mi, s);
}

#[cfg(target_arch = "x86_64")]
fn set_seconds(y: u16, mo: u8, d: u8, h: u8, mi: u8, sec: u8) {
    let b = read(0x0B);
    let binary = b & 0x04 != 0;
    let h24 = b & 0x02 != 0;
    let enc = |v: u8| if binary { v } else { (v / 10) << 4 | (v % 10) };
    let hour = if h24 {
        enc(h)
    } else {
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        enc(h12) | if h >= 12 { 0x80 } else { 0 }
    };
    write(0x0B, b | 0x80); // SET: pause updates while writing
    write(0x00, enc(sec));
    write(0x02, enc(mi));
    write(0x04, hour);
    write(0x07, enc(d));
    write(0x08, enc(mo));
    write(0x09, enc((y % 100) as u8));
    write(0x0B, b & !0x80);
    kprintln!("rtc: set to {:04}-{:02}-{:02} {:02}:{:02}", y, mo, d, h, mi);
}

/// Current (hour, minute, second), 24-hour clock.
#[cfg(target_arch = "x86_64")]
pub fn time() -> (u8, u8, u8) {
    // Wait for any in-progress update to finish so we don't read a torn value.
    for _ in 0..10_000 {
        if read(0x0A) & 0x80 == 0 {
            break;
        }
    }
    let (mut s, mut m, mut h) = (read(0x00), read(0x02), read(0x04));
    let b = read(0x0B);
    let pm = h & 0x80 != 0;
    h &= 0x7F;
    if b & 0x04 == 0 {
        s = bcd(s);
        m = bcd(m);
        h = bcd(h);
    }
    if b & 0x02 == 0 {
        // 12-hour mode
        h %= 12;
        if pm {
            h += 12;
        }
    }
    (h, m, s)
}

/// Current (year, month, day).
#[cfg(target_arch = "x86_64")]
pub fn date() -> (u16, u8, u8) {
    for _ in 0..10_000 {
        if read(0x0A) & 0x80 == 0 {
            break;
        }
    }
    let (mut d, mut mo, mut y) = (read(0x07), read(0x08), read(0x09));
    if read(0x0B) & 0x04 == 0 {
        d = bcd(d);
        mo = bcd(mo);
        y = bcd(y);
    }
    (2000 + y as u16, mo.clamp(1, 12), d.clamp(1, 31))
}

/// Seconds since 1970, by the clock (for file systems that count time that way).
pub fn unix_seconds() -> u32 {
    let (y, mo, d) = date();
    let (h, mi, s) = time();
    let days = crate::calendar::day_number(y, mo, d) - crate::calendar::day_number(1970, 1, 1);
    (days * 86_400 + h as i64 * 3600 + mi as i64 * 60 + s as i64).max(0) as u32
}

/// Date and time packed the way FAT/exFAT timestamps store them.
pub fn fat_timestamp() -> u32 {
    let (y, mo, d) = date();
    let (h, mi, s) = time();
    ((y.saturating_sub(1980) as u32) << 25) | (mo as u32) << 21 | (d as u32) << 16 | (h as u32) << 11 | (mi as u32) << 5 | (s as u32 / 2)
}
