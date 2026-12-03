//! A USB host controller of any kind: USB 3 (xHCI), USB 2 (EHCI) or USB 1 (UHCI on Intel
//! and VIA chipsets, OHCI on the others). The device code (drives, printers, phones, hubs,
//! keyboards and mice) talks to this and doesn't care which it is.

use alloc::vec::Vec;

use crate::ehci::Ehci;
use crate::memory::Dma;
use crate::ohci::Ohci;
use crate::uhci::Uhci;

/// Where the processor reaches a buffer a device was given the physical address of (heap and
/// DMA buffers are in the direct map).
pub fn virt(phys: u64) -> *mut u8 {
    (phys + crate::memory::hhdm()) as *mut u8
}

/// Whether a buffer reaches past 4 GiB, where 32-bit controllers (USB 1, some USB 2) can't go.
pub fn above_4g(phys: u64, len: usize) -> bool {
    phys + len as u64 > 1 << 32
}

/// Copy between a device's buffer (by physical address) and a bounce buffer.
pub fn copy_in(bounce: &mut Dma, phys: u64, len: usize) {
    unsafe { core::ptr::copy_nonoverlapping(virt(phys), bounce.ptr::<u8>(), len) };
}
pub fn copy_out(bounce: &Dma, phys: u64, len: usize) {
    unsafe { core::ptr::copy_nonoverlapping(bounce.ptr::<u8>(), virt(phys), len) };
}
use crate::xhci::{Completion, EpConfig, Speed, UsbError, Xhci};

pub enum Hc {
    X(Xhci),
    E(Ehci),
    U(Uhci),
    O(Ohci),
}

macro_rules! both {
    ($self:ident, $h:ident => $e:expr) => {
        match $self {
            Hc::X($h) => $e,
            Hc::E($h) => $e,
            Hc::U($h) => $e,
            Hc::O($h) => $e,
        }
    };
}

impl Hc {
    pub fn name(&self) -> &str {
        both!(self, h => &h.name)
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Hc::X(_) => "USB 3",
            Hc::E(_) => "USB 2",
            Hc::U(_) | Hc::O(_) => "USB 1",
        }
    }
    /// Intel ports were moved over from the USB 2 controller.
    pub fn switched_ports(&self) -> bool {
        matches!(self, Hc::X(h) if h.switched_ports)
    }
    /// Give moved Intel ports back to the USB 2 controller.
    pub fn unswitch_ports(&mut self) {
        if let Hc::X(h) = self {
            h.unswitch_ports();
        }
    }
    pub fn ports(&self) -> u8 {
        both!(self, h => h.ports())
    }
    pub fn portsc(&self, p: u8) -> u32 {
        both!(self, h => h.portsc(p))
    }
    pub fn poll(&mut self) {
        both!(self, h => h.poll())
    }
    pub fn take_port_changes(&mut self) -> Vec<u8> {
        both!(self, h => h.take_port_changes())
    }
    pub fn port_connected(&self, p: u8) -> bool {
        both!(self, h => h.port_connected(p))
    }
    pub fn take_connect_change(&self, p: u8) -> bool {
        both!(self, h => h.take_connect_change(p))
    }
    pub fn reset_port(&mut self, p: u8) -> Option<Speed> {
        both!(self, h => h.reset_port(p))
    }
    pub fn enable_slot(&mut self) -> Result<u8, UsbError> {
        both!(self, h => h.enable_slot())
    }
    pub fn disable_slot(&mut self, slot: u8) {
        both!(self, h => h.disable_slot(slot))
    }
    pub fn has_slot(&self, slot: u8) -> bool {
        both!(self, h => h.has_slot(slot))
    }
    pub fn address_device(&mut self, slot: u8, port: u8, route: u32, speed: Speed, tt: Option<(u8, u8, bool)>) -> Result<(), UsbError> {
        both!(self, h => h.address_device(slot, port, route, speed, tt))
    }
    pub fn set_ep0_mps(&mut self, slot: u8, mps: u16) -> Result<(), UsbError> {
        both!(self, h => h.set_ep0_mps(slot, mps))
    }
    pub fn configure_endpoints(&mut self, slot: u8, eps: &[EpConfig], hub: Option<u8>) -> Result<(), UsbError> {
        both!(self, h => h.configure_endpoints(slot, eps, hub))
    }
    pub fn recover_endpoint(&mut self, slot: u8, dci: u8) -> Result<(), UsbError> {
        both!(self, h => h.recover_endpoint(slot, dci))
    }
    pub fn control(&mut self, slot: u8, request_type: u8, request: u8, value: u16, index: u16, data: Option<(&Dma, usize)>) -> Result<usize, UsbError> {
        both!(self, h => h.control(slot, request_type, request, value, index, data))
    }
    pub fn queue(&mut self, slot: u8, dci: u8, buf: u64, len: usize) -> Result<(), UsbError> {
        both!(self, h => h.queue(slot, dci, buf, len))
    }
    pub fn bulk(&mut self, slot: u8, dci: u8, buf: u64, len: usize, timeout_ms: u64) -> Result<usize, UsbError> {
        both!(self, h => h.bulk(slot, dci, buf, len, timeout_ms))
    }
    pub fn take_completion(&mut self, slot: u8, dci: u8) -> Option<Completion> {
        match self {
            Hc::X(h) => h.take_completion(slot, dci),
            Hc::E(h) => h.take_completion(slot, dci),
            Hc::U(h) => h.take_completion(slot, dci),
            Hc::O(h) => h.take_completion(slot, dci),
        }
    }
    /// Isochronous packets (USB 3 controllers only; see Xhci::isoch).
    pub fn isoch(&mut self, slot: u8, dci: u8, packets: &[(u64, u32)]) -> Result<u64, UsbError> {
        match self {
            Hc::X(h) => h.isoch(slot, dci, packets),
            _ => Err(UsbError::Failed(0)),
        }
    }
    /// Isochronous packets with an event each: their TRBs (USB 3), or ids for IN packets of a
    /// high-speed device on a USB 2 controller (`Ehci::isoch_in`).
    pub fn isoch_trbs(&mut self, slot: u8, dci: u8, packets: &[(u64, u32)], each: bool, maxp: u16) -> Result<Vec<u64>, UsbError> {
        match self {
            Hc::X(h) => h.isoch_trbs(slot, dci, packets, each, maxp),
            Hc::E(h) if dci & 1 == 1 => packets.iter().map(|&(addr, len)| h.isoch_in(slot, dci, addr, len)).collect(),
            _ => Err(UsbError::Failed(0)),
        }
    }
    pub fn take_completions(&mut self, slot: u8, dci: u8) -> Vec<Completion> {
        match self {
            Hc::X(h) => h.take_completions(slot, dci),
            Hc::E(h) => h.take_iso_completions(slot, dci),
            _ => Vec::new(),
        }
    }
    pub fn is_ehci(&self) -> bool {
        matches!(self, Hc::E(_))
    }
    pub fn is_usb3(&self) -> bool {
        matches!(self, Hc::X(_))
    }
    pub fn shutdown(&mut self) {
        both!(self, h => h.shutdown())
    }
}
