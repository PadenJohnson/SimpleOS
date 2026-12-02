//! USB 1 (OHCI) host controllers, polled: AMD's, NVIDIA's, SiS's, ALi's and Apple's. Like
//! UHCI on Intel boards, they carry keyboards, mice and other slow devices on older PCs,
//! on ports of their own or as the companion of a USB 2 controller (`ehci.rs`). Control,
//! bulk and interrupt transfers; hubs work through `usb.rs`.
//!
//! The controller keeps lists of endpoint descriptors (EDs): control, bulk, and the periodic
//! one every frame (1 ms) visits, where interrupt endpoints sit. A transfer is a chain of
//! transfer descriptors (TDs) hung under an ED. Control and bulk transfers run one at a time
//! (Solon's USB code waits for each); each data stage is one TD of up to 8 KiB through a
//! buffer below 4 GiB, the most the controller reaches.

use alloc::string::String;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};

use crate::interrupts::{HZ, TICKS};
use crate::memory::{map_mmio, Dma};
use crate::pci;
use crate::xhci::{Completion, EpConfig, EpType, Speed, UsbError, CC_SHORT, CC_SUCCESS};

// Registers.
const CONTROL: u64 = 0x04;
const COMMAND_STATUS: u64 = 0x08;
const INT_STATUS: u64 = 0x0C;
const INT_DISABLE: u64 = 0x14;
const HCCA: u64 = 0x18;
const CONTROL_HEAD: u64 = 0x20;
const CONTROL_CURRENT: u64 = 0x24;
const BULK_HEAD: u64 = 0x28;
const BULK_CURRENT: u64 = 0x2C;
const FM_INTERVAL: u64 = 0x34;
const PERIODIC_START: u64 = 0x40;
const LS_THRESHOLD: u64 = 0x44;
const RH_DESC_A: u64 = 0x48;
const RH_STATUS: u64 = 0x50;
const RH_PORT: u64 = 0x54;

// Port status (read) and commands (write).
const CCS: u32 = 1 << 0;
const PES: u32 = 1 << 1;
const PRS: u32 = 1 << 4;
const PPS: u32 = 1 << 8;
const LSDA: u32 = 1 << 9;
const CSC: u32 = 1 << 16;
const PRSC: u32 = 1 << 20;
const CHANGES: u32 = 0x1F << 16;

// ED dword 0.
const ED_LOW: u32 = 1 << 13;
const ED_SKIP: u32 = 1 << 14;
// TD dword 0.
const TD_ROUND: u32 = 1 << 18;
const DP_SETUP: u32 = 0 << 19;
const DP_OUT: u32 = 1 << 19;
const DP_IN: u32 = 2 << 19;
const NO_INT: u32 = 7 << 21;
const T_CARRY: u32 = 0 << 24;
const T_DATA0: u32 = 2 << 24;
const T_DATA1: u32 = 3 << 24;
const CC_NOT_ACCESSED: u32 = 0xF << 28;

const POOL: usize = 16 * 1024;
const HCCA_AREA: usize = 0; // 256 bytes
const ED_AREA: usize = 256; // 16 bytes each
const N_ED: usize = 160;
const TD_AREA: usize = ED_AREA + N_ED * 16; // 16 bytes each
const N_TD: usize = 64;
/// TDs 0..4 carry control and bulk transfers (setup, data, status, and the empty one every
/// list ends with); then two per interrupt endpoint.
const XFER_TDS: usize = 4;
const SETUP_AREA: usize = TD_AREA + N_TD * 16;
const INT_BUF_AREA: usize = SETUP_AREA + 64; // 64 bytes per interrupt endpoint
const BOUNCE: usize = 8 * 1024; // one TD reaches two pages

fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

fn wait_until(ms: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = ticks() + ms * HZ / 1000 + 1;
    loop {
        if f() {
            return true;
        }
        if ticks() > end {
            return f();
        }
        core::hint::spin_loop();
    }
}

struct Dev {
    speed: Speed,
    /// Endpoint EDs by xHCI-style index (EP0 = 1, OUT n = 2n, IN n = 2n+1).
    ed: [Option<usize>; 32],
}

struct IntEp {
    slot: u8,
    dci: u8,
    ed: usize,
    td: usize,
    len: usize,
    buf: u64,
    pending: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum List {
    Control,
    Bulk,
    Periodic,
}

pub struct Ohci {
    pub name: String,
    regs: u64,
    ports: u8,
    pool: Dma,
    bounce: Dma,
    devs: Vec<Option<Dev>>,
    reserved: Vec<bool>,
    port_changes: Vec<u8>,
    ints: Vec<IntEp>,
    ed_list: [Option<List>; N_ED],
}

impl Ohci {
    pub fn init(dev: &pci::Device) -> Option<Ohci> {
        let (bar, size) = dev.bar(0)?;
        dev.enable();
        let regs = map_mmio(bar, size.max(0x100));
        let mut o = Ohci {
            name: alloc::format!("{:04x}:{:04x}", dev.vendor, dev.device),
            regs,
            ports: 0,
            pool: Dma::below_4g(POOL, 4096)?,
            bounce: Dma::below_4g(BOUNCE, 4096)?,
            devs: (0..128).map(|_| None).collect(),
            reserved: alloc::vec![false; 128],
            port_changes: Vec::new(),
            ints: Vec::new(),
            ed_list: [None; N_ED],
        };
        // Take it from the firmware's SMM driver (ownership change request).
        if o.r(CONTROL) & (1 << 8) != 0 {
            o.w(COMMAND_STATUS, 1 << 3);
            if !wait_until(1000, || o.r(CONTROL) & (1 << 8) == 0) {
                kprintln!("ohci {}: firmware didn't let go; taking it anyway", o.name);
            }
        }
        let fi = match o.r(FM_INTERVAL) & 0x3FFF {
            0 => 0x2EDF,
            v => v,
        };
        o.w(INT_DISABLE, 0xC000_007F);
        o.w(COMMAND_STATUS, 1); // controller reset (returns within 10 us, in "suspend")
        if !wait_until(30, || o.r(COMMAND_STATUS) & 1 == 0) {
            kprintln!("ohci {}: reset timed out", o.name);
            return None;
        }
        // Everything up to "operational" has to happen within 2 ms of the reset.
        o.w(HCCA, o.pool.phys() as u32);
        o.w(CONTROL_HEAD, 0);
        o.w(BULK_HEAD, 0);
        o.w(INT_STATUS, 0xFFFF_FFFF);
        let fit = (o.r(FM_INTERVAL) & (1 << 31)) ^ (1 << 31);
        let fsmps = (6 * (fi - 210)) / 7;
        o.w(FM_INTERVAL, fit | fsmps << 16 | fi);
        o.w(PERIODIC_START, fi * 9 / 10);
        o.w(LS_THRESHOLD, 0x628);
        // Operational, control:bulk 4:1, periodic, control and bulk lists on.
        o.w(CONTROL, 3 | 1 << 2 | 1 << 4 | 1 << 5 | 2 << 6);
        if o.r(CONTROL) & (3 << 6) != 2 << 6 {
            kprintln!("ohci {}: controller did not start", o.name);
            return None;
        }
        // The root hub: power its ports and give the power time to settle.
        let a = o.r(RH_DESC_A);
        o.ports = (a & 0xFF).clamp(1, 15) as u8;
        o.w(RH_STATUS, 1 << 16); // global power on
        for p in 1..=o.ports {
            o.w(RH_PORT + 4 * (p as u64 - 1), PPS);
        }
        wait_until(((a >> 24) * 2).max(20) as u64, || false);
        for p in 1..=o.ports {
            if o.portsc(p) & CCS != 0 {
                o.port_changes.push(p);
            }
        }
        kprintln!("ohci {}: {} ports", o.name, o.ports);
        Some(o)
    }

    fn r(&self, off: u64) -> u32 {
        unsafe { read_volatile((self.regs + off) as *const u32) }
    }
    fn w(&self, off: u64, v: u32) {
        unsafe { write_volatile((self.regs + off) as *mut u32, v) }
    }

    // ---- pool ----------------------------------------------------------------------

    fn pw(&self, off: usize, v: u32) {
        unsafe { write_volatile((self.pool.ptr::<u8>() as usize + off) as *mut u32, v) }
    }
    fn pr(&self, off: usize) -> u32 {
        unsafe { read_volatile((self.pool.ptr::<u8>() as usize + off) as *const u32) }
    }
    fn ed_phys(&self, i: usize) -> u32 {
        (self.pool.phys() + (ED_AREA + 16 * i) as u64) as u32
    }
    fn edw(&self, i: usize, dw: usize, v: u32) {
        self.pw(ED_AREA + 16 * i + 4 * dw, v)
    }
    fn edr(&self, i: usize, dw: usize) -> u32 {
        self.pr(ED_AREA + 16 * i + 4 * dw)
    }
    fn td_phys(&self, i: usize) -> u32 {
        (self.pool.phys() + (TD_AREA + 16 * i) as u64) as u32
    }
    fn tdw(&self, i: usize, dw: usize, v: u32) {
        self.pw(TD_AREA + 16 * i + 4 * dw, v)
    }
    fn tdr(&self, i: usize, dw: usize) -> u32 {
        self.pr(TD_AREA + 16 * i + 4 * dw)
    }

    /// Fill a TD; `buf` 0 / `len` 0 is a zero-length packet.
    fn set_td(&self, i: usize, flags: u32, buf: u32, len: usize, next: usize) {
        self.tdw(i, 0, CC_NOT_ACCESSED | NO_INT | TD_ROUND | flags);
        self.tdw(i, 1, if len == 0 { 0 } else { buf });
        self.tdw(i, 2, self.td_phys(next));
        self.tdw(i, 3, if len == 0 { 0 } else { buf + len as u32 - 1 });
    }

    /// Bytes a retired TD of `len` moved (CBP is 0 once all of it went).
    fn td_moved(&self, i: usize, len: usize, buf: u32) -> usize {
        match self.tdr(i, 1) {
            0 => len,
            cbp => (cbp.saturating_sub(buf) as usize).min(len),
        }
    }

    fn new_ed(&mut self, list: List, addr: u8, ep: u8, speed: Speed, mps: u16, tail: usize) -> Option<usize> {
        let i = (0..N_ED).find(|&i| self.ed_list[i].is_none())?;
        self.ed_list[i] = Some(list);
        let low = if speed == Speed::Low { ED_LOW } else { 0 };
        self.edw(i, 0, addr as u32 | (ep as u32 & 0xF) << 7 | low | (mps as u32 & 0x7FF) << 16);
        self.edw(i, 1, self.td_phys(tail));
        self.edw(i, 2, self.td_phys(tail));
        // On the front of its list.
        match list {
            List::Control => {
                self.edw(i, 3, self.r(CONTROL_HEAD));
                fence(Ordering::SeqCst);
                self.w(CONTROL_HEAD, self.ed_phys(i));
            }
            List::Bulk => {
                self.edw(i, 3, self.r(BULK_HEAD));
                fence(Ordering::SeqCst);
                self.w(BULK_HEAD, self.ed_phys(i));
            }
            List::Periodic => {
                self.edw(i, 3, self.pr(HCCA_AREA));
                fence(Ordering::SeqCst);
                for k in 0..32 {
                    self.pw(HCCA_AREA + 4 * k, self.ed_phys(i));
                }
            }
        }
        Some(i)
    }

    /// Take an ED off its list; the controller has forgotten it a couple of frames later.
    fn remove_ed(&mut self, i: usize) {
        let Some(list) = self.ed_list[i] else { return };
        self.edw(i, 0, self.edr(i, 0) | ED_SKIP);
        let me = self.ed_phys(i);
        let next = self.edr(i, 3);
        let head_reg = match list {
            List::Control => Some(CONTROL_HEAD),
            List::Bulk => Some(BULK_HEAD),
            List::Periodic => None,
        };
        let head = match head_reg {
            Some(r) => self.r(r),
            None => self.pr(HCCA_AREA),
        };
        if head == me {
            match head_reg {
                Some(r) => self.w(r, next),
                None => (0..32).for_each(|k| self.pw(HCCA_AREA + 4 * k, next)),
            }
        } else {
            for p in 0..N_ED {
                if self.ed_list[p] == Some(list) && self.edr(p, 3) == me {
                    self.edw(p, 3, next);
                }
            }
        }
        fence(Ordering::SeqCst);
        wait_until(3, || false);
        // The controller may still have pointed at it as its current ED.
        match list {
            List::Control if self.r(CONTROL_CURRENT) == me => self.w(CONTROL_CURRENT, 0),
            List::Bulk if self.r(BULK_CURRENT) == me => self.w(BULK_CURRENT, 0),
            _ => {}
        }
        self.ed_list[i] = None;
    }

    // ---- ports ---------------------------------------------------------------------

    fn port_reg(&self, p: u8) -> u64 {
        RH_PORT + 4 * (p as u64 - 1)
    }
    pub fn portsc(&self, p: u8) -> u32 {
        self.r(self.port_reg(p))
    }
    pub fn ports(&self) -> u8 {
        self.ports
    }
    pub fn port_connected(&self, p: u8) -> bool {
        self.portsc(p) & CCS != 0
    }
    pub fn take_connect_change(&self, p: u8) -> bool {
        let v = self.portsc(p);
        self.w(self.port_reg(p), v & CHANGES);
        v & CSC != 0
    }
    pub fn take_port_changes(&mut self) -> Vec<u8> {
        let mut v = core::mem::take(&mut self.port_changes);
        v.sort_unstable();
        v.dedup();
        v
    }
    pub fn poll(&mut self) {
        // Let the controller report finished transfers again (we read the TDs themselves).
        self.w(INT_STATUS, 1 << 1);
        for p in 1..=self.ports {
            if self.portsc(p) & CSC != 0 {
                self.port_changes.push(p);
            }
        }
    }

    pub fn reset_port(&mut self, p: u8) -> Option<Speed> {
        if self.portsc(p) & CCS == 0 {
            return None;
        }
        self.w(self.port_reg(p), PRS);
        if !wait_until(100, || self.portsc(p) & PRSC != 0) {
            kprintln!("ohci {}: port {} reset timed out", self.name, p);
        }
        self.w(self.port_reg(p), PRSC);
        wait_until(20, || false); // reset recovery
        let v = self.portsc(p);
        if v & PES == 0 {
            kprintln!("ohci {}: port {} didn't enable", self.name, p);
            return None;
        }
        Some(if v & LSDA != 0 { Speed::Low } else { Speed::Full })
    }

    // ---- devices -------------------------------------------------------------------

    pub fn enable_slot(&mut self) -> Result<u8, UsbError> {
        let s = (1..128).find(|&s| !self.reserved[s] && self.devs[s].is_none()).ok_or(UsbError::Failed(9))?;
        self.reserved[s] = true;
        Ok(s as u8)
    }

    pub fn disable_slot(&mut self, slot: u8) {
        if let Some(d) = self.devs.get_mut(slot as usize).and_then(|d| d.take()) {
            for e in d.ed.iter().flatten() {
                self.remove_ed(*e);
            }
        }
        self.ints.retain(|e| e.slot != slot);
        if let Some(r) = self.reserved.get_mut(slot as usize) {
            *r = false;
        }
    }

    pub fn has_slot(&self, slot: u8) -> bool {
        matches!(self.devs.get(slot as usize), Some(Some(_)))
    }

    pub fn address_device(&mut self, slot: u8, _port: u8, _route: u32, speed: Speed, _tt: Option<(u8, u8, bool)>) -> Result<(), UsbError> {
        if !(1..128).contains(&slot) {
            return Err(UsbError::NoDevice);
        }
        let e = self.new_ed(List::Control, 0, 0, speed, 8, XFER_TDS - 1).ok_or(UsbError::Failed(9))?;
        let mut ed = [None; 32];
        ed[1] = Some(e);
        self.devs[slot as usize] = Some(Dev { speed, ed });
        self.control(slot, 0x00, 5, slot as u16, 0, None)?; // SET_ADDRESS (still at address 0)
        wait_until(3, || false);
        self.edw(e, 0, (self.edr(e, 0) & !0x7F) | slot as u32);
        Ok(())
    }

    fn ed_of(&self, slot: u8, dci: u8) -> Result<usize, UsbError> {
        self.devs.get(slot as usize).and_then(|d| d.as_ref()).and_then(|d| d.ed[dci as usize]).ok_or(UsbError::NoDevice)
    }

    pub fn set_ep0_mps(&mut self, slot: u8, mps: u16) -> Result<(), UsbError> {
        let e = self.ed_of(slot, 1)?;
        self.edw(e, 0, (self.edr(e, 0) & !(0x7FF << 16)) | (mps as u32 & 0x7FF) << 16);
        Ok(())
    }

    pub fn configure_endpoints(&mut self, slot: u8, eps: &[EpConfig], _hub: Option<u8>) -> Result<(), UsbError> {
        let speed = self.devs.get(slot as usize).and_then(|d| d.as_ref()).ok_or(UsbError::NoDevice)?.speed;
        for ep in eps {
            let (list, tail) = match ep.kind {
                EpType::BulkIn | EpType::BulkOut => (List::Bulk, XFER_TDS - 1),
                EpType::InterruptIn => {
                    let Some(td) = (XFER_TDS..N_TD - 1).step_by(2).find(|&t| !self.ints.iter().any(|e| e.td == t)) else { continue };
                    (List::Periodic, td + 1)
                }
                EpType::IsochOut | EpType::IsochIn => continue, // USB sound: USB 3 controllers only
            };
            let e = self.new_ed(list, slot, ep.dci / 2, speed, ep.max_packet, tail).ok_or(UsbError::Failed(9))?;
            if let Some(Some(d)) = self.devs.get_mut(slot as usize) {
                d.ed[ep.dci as usize] = Some(e);
            }
            if list == List::Periodic {
                self.ints.push(IntEp { slot, dci: ep.dci, ed: e, td: tail - 1, len: 0, buf: 0, pending: false });
            }
        }
        Ok(())
    }

    /// After a stall: clear the halt and the data toggle the ED carries.
    pub fn recover_endpoint(&mut self, slot: u8, dci: u8) -> Result<(), UsbError> {
        let e = self.ed_of(slot, dci)?;
        self.edw(e, 0, self.edr(e, 0) | ED_SKIP);
        self.edw(e, 2, self.edr(e, 1));
        self.edw(e, 0, self.edr(e, 0) & !ED_SKIP);
        Ok(())
    }

    // ---- transfers -------------------------------------------------------------------

    /// Hang TDs `first..last` (chained, ending at the empty `tail`) on ED `e` and wait until
    /// the controller reaches the tail or halts.
    fn run(&mut self, e: usize, first: usize, tail: usize, list: List, timeout_ms: u64) -> Result<(), UsbError> {
        self.edw(e, 0, self.edr(e, 0) | ED_SKIP);
        self.edw(e, 1, self.td_phys(tail));
        let carry = self.edr(e, 2) & 2;
        fence(Ordering::SeqCst);
        self.edw(e, 2, self.td_phys(first) | carry);
        fence(Ordering::SeqCst);
        self.edw(e, 0, self.edr(e, 0) & !ED_SKIP);
        match list {
            List::Control => self.w(COMMAND_STATUS, 1 << 1),
            List::Bulk => self.w(COMMAND_STATUS, 1 << 2),
            List::Periodic => {}
        }
        let tail_phys = self.td_phys(tail);
        let done = wait_until(timeout_ms, || {
            let h = self.edr(e, 2);
            h & 1 != 0 || h & !0xF == tail_phys
        });
        let halted = self.edr(e, 2) & 1 != 0;
        if !done || halted {
            // Stop it and forget what's left; the toggle starts over.
            self.edw(e, 0, self.edr(e, 0) | ED_SKIP);
            wait_until(2, || false);
            self.edw(e, 2, tail_phys);
            self.edw(e, 0, self.edr(e, 0) & !ED_SKIP);
            if !done {
                return Err(UsbError::Timeout);
            }
            // Which TD failed, and how.
            let cc = (first..tail).map(|i| self.tdr(i, 0) >> 28).find(|&c| c != 0 && c != 0xF && c != 0xE).unwrap_or(5);
            return Err(if cc == 4 { UsbError::Stall } else { UsbError::Failed(cc as u8) });
        }
        Ok(())
    }

    pub fn control(&mut self, slot: u8, request_type: u8, request: u8, value: u16, index: u16, data: Option<(&Dma, usize)>) -> Result<usize, UsbError> {
        let e = self.ed_of(slot, 1)?;
        let dir_in = request_type & 0x80 != 0;
        let len = data.map(|(_, l)| l).unwrap_or(0).min(BOUNCE);
        let setup = [request_type, request, value as u8, (value >> 8) as u8, index as u8, (index >> 8) as u8, len as u8, (len >> 8) as u8];
        for (k, b) in setup.iter().enumerate() {
            unsafe { write_volatile((self.pool.ptr::<u8>() as usize + SETUP_AREA + k) as *mut u8, *b) };
        }
        if let (Some((buf, _)), false) = (data, dir_in) {
            crate::hc::copy_in(&mut self.bounce, buf.phys(), len);
        }
        let setup_phys = (self.pool.phys() + SETUP_AREA as u64) as u32;
        let bounce = self.bounce.phys() as u32;
        let tail = XFER_TDS - 1;
        let status_dp = if dir_in && len > 0 { DP_OUT } else { DP_IN };
        if len > 0 {
            self.set_td(0, DP_SETUP | T_DATA0, setup_phys, 8, 1);
            self.set_td(1, if dir_in { DP_IN } else { DP_OUT } | T_DATA1, bounce, len, 2);
            self.set_td(2, status_dp | T_DATA1, 0, 0, tail);
        } else {
            self.set_td(0, DP_SETUP | T_DATA0, setup_phys, 8, 2);
            self.set_td(2, status_dp | T_DATA1, 0, 0, tail);
        }
        self.run(e, 0, tail, List::Control, 1000)?;
        let got = if len > 0 { self.td_moved(1, len, bounce) } else { 0 };
        if let (Some((buf, _)), true) = (data, dir_in) {
            crate::hc::copy_out(&self.bounce, buf.phys(), got);
        }
        Ok(if dir_in { got } else { len })
    }

    /// Bulk transfer and wait, 8 KiB at a time through the low buffer. Returns the bytes moved
    /// (a short packet ends it).
    pub fn bulk(&mut self, slot: u8, dci: u8, buf: u64, len: usize, timeout_ms: u64) -> Result<usize, UsbError> {
        let e = self.ed_of(slot, dci)?;
        let dir_in = dci & 1 == 1;
        let bounce = self.bounce.phys() as u32;
        let tail = XFER_TDS - 1;
        let mut done = 0;
        loop {
            let piece = (len - done).min(BOUNCE);
            if !dir_in {
                crate::hc::copy_in(&mut self.bounce, buf + done as u64, piece);
            }
            self.set_td(0, if dir_in { DP_IN } else { DP_OUT } | T_CARRY, bounce, piece, tail);
            self.run(e, 0, tail, List::Bulk, timeout_ms)?;
            let got = self.td_moved(0, piece, bounce);
            if dir_in {
                crate::hc::copy_out(&self.bounce, buf + done as u64, got);
            }
            done += got;
            if got < piece || done >= len {
                return Ok(done);
            }
        }
    }

    /// Start an interrupt IN transfer; `take_completion` collects it.
    pub fn queue(&mut self, slot: u8, dci: u8, buf: u64, len: usize) -> Result<(), UsbError> {
        let k = self.ints.iter().position(|e| e.slot == slot && e.dci == dci).ok_or(UsbError::NoDevice)?;
        let (e, td) = (self.ints[k].ed, self.ints[k].td);
        let len = len.min(64);
        let at = (self.pool.phys() + (INT_BUF_AREA + 64 * td) as u64) as u32;
        self.set_td(td, DP_IN | T_CARRY, at, len, td + 1);
        self.edw(e, 0, self.edr(e, 0) | ED_SKIP);
        self.edw(e, 1, self.td_phys(td + 1));
        let carry = self.edr(e, 2) & 2;
        fence(Ordering::SeqCst);
        self.edw(e, 2, self.td_phys(td) | carry);
        fence(Ordering::SeqCst);
        self.edw(e, 0, self.edr(e, 0) & !ED_SKIP);
        let ie = &mut self.ints[k];
        ie.len = len;
        ie.buf = buf;
        ie.pending = true;
        Ok(())
    }

    pub fn take_completion(&mut self, slot: u8, dci: u8) -> Option<Completion> {
        let k = self.ints.iter().position(|e| e.slot == slot && e.dci == dci && e.pending)?;
        let (e, td, len, buf) = (self.ints[k].ed, self.ints[k].td, self.ints[k].len, self.ints[k].buf);
        let head = self.edr(e, 2);
        if head & 1 == 0 && head & !0xF != self.td_phys(td + 1) {
            return None; // still waiting for the device
        }
        self.ints[k].pending = false;
        let cc = self.tdr(td, 0) >> 28;
        if head & 1 != 0 || cc != 0 {
            // Halted: put the ED back to empty for the next try.
            self.edw(e, 0, self.edr(e, 0) | ED_SKIP);
            self.edw(e, 2, self.td_phys(td + 1));
            self.edw(e, 0, self.edr(e, 0) & !ED_SKIP);
            return Some(Completion { slot, dci, code: if cc == 4 { 6 } else { 4 }, residual: len as u32, trb: 0 });
        }
        let at = (self.pool.phys() + (INT_BUF_AREA + 64 * td) as u64) as u32;
        let got = self.td_moved(td, len, at);
        unsafe {
            let src = (self.pool.ptr::<u8>() as usize + INT_BUF_AREA + 64 * td) as *const u8;
            core::ptr::copy_nonoverlapping(src, crate::hc::virt(buf), got);
        }
        let code = if got == len { CC_SUCCESS } else { CC_SHORT };
        Some(Completion { slot, dci, code, residual: (len - got) as u32, trb: 0 })
    }

    pub fn shutdown(&mut self) {
        self.w(CONTROL, 0); // reset state: the ports go quiet
        kprintln!("ohci {}: stopped for power off", self.name);
    }
}
