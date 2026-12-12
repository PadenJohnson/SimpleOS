//! The old BIOS's first stage (mbr.s), built as a program of its own and copied into the
//! disk's first sector by `mkimg bios-install`.

#![no_std]
#![no_main]

core::arch::global_asm!(include_str!("mbr.s"));

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
