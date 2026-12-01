//! Deep sleep on 64-bit ARM: not yet (PSCI's CPU_SUSPEND and each board's own power control
//! would be needed). Light sleep works everywhere: the screen and disks off, the computer on.

use core::sync::atomic::{AtomicBool, Ordering::SeqCst};

pub fn init(_free_low: &[(u64, u64)]) {}

pub static AVAILABLE: AtomicBool = AtomicBool::new(false);

pub fn available() -> bool {
    AVAILABLE.load(SeqCst)
}

pub fn low_page() -> Option<u64> {
    None
}


pub fn suspend(_acpi: &crate::power::Acpi) -> Result<(), &'static str> {
    Err("deep sleep isn't available on ARM yet")
}
