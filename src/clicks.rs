//! How clicks are read, for people whose hands are slow or unsteady (Settings > Mouse): how
//! long a double-click may take, whether one click opens things (photos, songs, files,
//! folders, documents) instead of two, and how far the mouse may wobble during a click before
//! it counts as a drag (that part is in `Desktop::on_mouse`).

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering::Relaxed};

/// The longest a double-click may take (ticks, 100 a second).
static WINDOW: AtomicU64 = AtomicU64::new(50);
/// One click opens what a double-click opens.
static ONE: AtomicBool = AtomicBool::new(false);
/// How far (desktop pixels) the pointer may move while the button is down and still be a
/// click.
static SLOP: AtomicI32 = AtomicI32::new(4);

pub fn set(window: u64, one_click: bool, steady: bool) {
    WINDOW.store(window, Relaxed);
    ONE.store(one_click, Relaxed);
    SLOP.store(if steady { 10 } else { 4 }, Relaxed);
}

/// A second click soon enough after one at `last` (ticks) to make a double-click.
pub fn double(last: u64, now: u64) -> bool {
    now.saturating_sub(last) <= WINDOW.load(Relaxed)
}

/// Whether a click on a photo, song, file, folder or document opens it: on a double-click,
/// or on any click when one click opens things.
pub fn opens(double: bool) -> bool {
    double || ONE.load(Relaxed)
}

pub fn one_click() -> bool {
    ONE.load(Relaxed)
}

pub fn slop() -> i32 {
    SLOP.load(Relaxed)
}
