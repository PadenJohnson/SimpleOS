//! Which commit this kernel was built from, and that commit's time (set by build.rs). Kept in
//! this one small file and read through functions that aren't inlined: every commit changes
//! it, and only this file then has to be compiled again for that, not the big files that show
//! it (the desktop's log viewer, the crash screen).

/// Marks this file as a Solon kernel, with its build and commit time (seconds since 1970),
/// so an update on a USB drive can be recognised and compared.
#[used]
pub static KERNEL_MARK: &str = concat!("SOLON-KERNEL:", env!("SOLON_BUILD"), ":", env!("SOLON_BUILD_TIME"), ";");

/// The commit, e.g. "a93a5c0" ("+" after it: built with changes not yet committed).
#[inline(never)]
pub fn build() -> &'static str {
    env!("SOLON_BUILD")
}

/// The commit's time, in seconds since 1970.
#[inline(never)]
pub fn build_time() -> u64 {
    env!("SOLON_BUILD_TIME").parse().unwrap_or(0)
}
