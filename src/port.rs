//! I/O ports, the PC's separate address space for old devices (the PS/2 controller, the
//! real-time clock, PCI configuration, the serial port...). On 64-bit ARM there are none:
//! reading one gives all ones (as a PC does where nothing answers) and writing does nothing,
//! so those drivers simply find no device.

#[cfg(target_arch = "x86_64")]
pub use x86_64::instructions::port::Port;

#[cfg(not(target_arch = "x86_64"))]
mod none {
    use core::marker::PhantomData;

    /// What an absent port reads as.
    pub trait PortValue: Copy {
        const NONE: Self;
    }
    impl PortValue for u8 {
        const NONE: u8 = 0xFF;
    }
    impl PortValue for u16 {
        const NONE: u16 = 0xFFFF;
    }
    impl PortValue for u32 {
        const NONE: u32 = 0xFFFF_FFFF;
    }

    pub struct Port<T>(PhantomData<T>);

    impl<T: PortValue> Port<T> {
        pub const fn new(_port: u16) -> Port<T> {
            Port(PhantomData)
        }
        /// # Safety
        /// Mirrors the PC version's signature.
        pub unsafe fn read(&mut self) -> T {
            T::NONE
        }
        /// # Safety
        /// Mirrors the PC version's signature.
        pub unsafe fn write(&mut self, _v: T) {}
    }
}

#[cfg(not(target_arch = "x86_64"))]
pub use none::Port;
