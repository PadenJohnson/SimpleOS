//! USB 1 (UHCI) host controllers, polled: Intel's and VIA's. On PCs from before about 2010
//! these carry the keyboard, the mouse and anything else slow, either on ports of their own
//! or as the "companion" of a USB 2 controller, which hands them its full and low-speed
//! devices (`ehci.rs`). Control, bulk and interrupt transfers; hubs work through `usb.rs`.
//!
//! Every frame (1 ms) the controller walks the frame list: one queue head per interrupt
//! endpoint, then one for control and bulk transfers, which run one at a time (Solon's USB
//! code waits for each). The controller only reaches the first 4 GiB, so its structures live
//! there and data goes through a buffer there.

use alloc::string::String;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};
use x86_64::instructions::port::Port;

use crate::interrupts::{HZ, TICKS};
use crate::memory::Dma;
use crate::pci;
use crate::xhci::{Completion, EpConfig, EpType, Speed, UsbError, CC_SHORT, CC_SUCCESS};

// Registers (I/O ports from BAR 4).
const USBCMD: u16 = 0x00;
const USBSTS: u16 = 0x02;
const USBINTR: u16 = 0x04;
const FRNUM: u16 = 0x06;
const FRBASEADD: u16 = 0x08;
const SOFMOD: u16 = 0x0C;
const PORTSC: u16 = 0x10;

// Port bits.
const CCS: u16 = 1 << 0;
const CSC: u16 = 1 << 1;
const PE: u16 = 1 << 2;
const PEC: u16 = 1 << 3;
const LSDA: u16 = 1 << 8;
const PR: u16 = 1 << 9;
const WC: u16 = CSC | PEC;

// Link pointers.
const T: u32 = 1; // terminate
const Q: u32 = 2; // points at a queue head
const VF: u32 = 4; // depth first: carry on down this queue in the same frame

// TD status (second dword).
const ACTIVE: u32 = 1 << 23;
const STALLED: u32 = 1 << 22;
const ERRORS: u32 = 0x76 << 16; // stalled, data buffer, babble, CRC/timeout, bit stuff
const IOC: u32 = 1 << 24;
const LS: u32 = 1 << 26;
const SPD: u32 = 1 << 29;

const PID_SETUP: u32 = 0x2D;
const PID_IN: u32 = 0x69;
const PID_OUT: u32 = 0xE1;

const POOL: usize = 32 * 1024;
const FRAMES: usize = 0; // 1024 links
const QH_AREA: usize = 4096; // 16 bytes each
const N_QH: usize = 32;
const TD_AREA: usize = QH_AREA + N_QH * 16; // 32 bytes each
const N_TD: usize = 640;
/// The first TDs belong to interrupt endpoints, one each; the rest carry transfers.
const INT_TDS: usize = 16;
const SETUP_AREA: usize = TD_AREA + N_TD * 32;
const INT_BUF_AREA: usize = SETUP_AREA + 64; // 64 bytes per interrupt endpoint
const BOUNCE: usize = 16 * 1024;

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

#[derive(Clone, Copy, Default)]
struct Ep {
    mps: u16,
    toggle: bool,
}

struct Dev {
    speed: Speed,
    eps: [Ep; 32],
}

struct IntEp {
    slot: u8,
    dci: u8,
    qh: usize,
    td: usize,
    len: usize,
    buf: u64,
    pending: bool,
}

pub struct Uhci {
    pub name: String,
    io: u16,
    ports: u8,
    pool: Dma,
    bounce: Dma,
    devs: Vec<Option<Dev>>,
    reserved: Vec<bool>,
    port_changes: Vec<u8>,
    ints: Vec<IntEp>,
    qh_used: [bool; N_QH],
}

impl Uhci {
    pub fn init(dev: &pci::Device) -> Option<Uhci> {
        let bar = dev.read(0x20);
        if bar & 1 == 0 || bar & 0xFFE0 == 0 {
            return None;
        }
        let io = (bar & 0xFFE0) as u16;
        let cmd = dev.read(0x04) & 0xFFFF;
        dev.write(0x04, cmd | 0b101 | 1 << 10); // I/O decoding, bus master, no legacy interrupts
        // Take it from the firmware: no more keyboard emulation or SMIs (Linux writes this too).
        pci::write16(dev.bus, dev.dev, dev.func, 0xC0, 0x8F00);

        let mut u = Uhci {
            name: alloc::format!("{:04x}:{:04x}", dev.vendor, dev.device),
            io,
            ports: 0,
            pool: Dma::below_4g(POOL, 4096)?,
            bounce: Dma::below_4g(BOUNCE, 4096)?,
            devs: (0..128).map(|_| None).collect(),
            reserved: alloc::vec![false; 128],
            port_changes: Vec::new(),
            ints: Vec::new(),
            qh_used: [false; N_QH],
        };
        u.w16(USBCMD, 0);
        wait_until(20, || u.r16(USBSTS) & (1 << 5) != 0);
        u.w16(USBCMD, 1 << 1); // controller reset
        if !wait_until(50, || u.r16(USBCMD) & (1 << 1) == 0) {
            kprintln!("uhci {}: reset timed out", u.name);
            return None;
        }
        u.w16(USBINTR, 0);
        u.w16(USBSTS, 0x3F);

        // Queue head 0 runs control and bulk transfers; every frame ends with it.
        u.qh_used[0] = true;
        u.qhw(0, 0, T);
        u.qhw(0, 1, T);
        let head = u.qh_phys(0) | Q;
        for f in 0..1024 {
            u.pw(FRAMES + 4 * f, head);
        }
        fence(Ordering::SeqCst);
        u.w16(FRNUM, 0);
        u.w32(FRBASEADD, u.pool.phys() as u32);
        unsafe { Port::<u8>::new(io + SOFMOD).write(0x40) };
        u.w16(USBCMD, 1 | 1 << 6 | 1 << 7); // run, configured, 64-byte packets
        if !wait_until(20, || u.r16(USBSTS) & (1 << 5) == 0) {
            kprintln!("uhci {}: controller did not start", u.name);
            return None;
        }
        // Two ports as a rule; count the registers that look like ports (bit 7 reads 1).
        u.ports = (0..8u8).take_while(|&p| {
            let v = u.r16(PORTSC + 2 * p as u16);
            v & 0x80 != 0 && v != 0xFFFF
        }).count().max(2) as u8;
        for p in 1..=u.ports {
            if u.portsc(p) & CCS as u32 != 0 {
                u.port_changes.push(p);
            }
        }
        kprintln!("uhci {}: {} ports", u.name, u.ports);
        Some(u)
    }

    fn r16(&self, r: u16) -> u16 {
        unsafe { Port::<u16>::new(self.io + r).read() }
    }
    fn w16(&self, r: u16, v: u16) {
        unsafe { Port::<u16>::new(self.io + r).write(v) }
    }
    fn w32(&self, r: u16, v: u32) {
        unsafe { Port::<u32>::new(self.io + r).write(v) }
    }

    // ---- pool ----------------------------------------------------------------------

    fn pw(&self, off: usize, v: u32) {
        unsafe { write_volatile((self.pool.ptr::<u8>() as usize + off) as *mut u32, v) }
    }
    fn pr(&self, off: usize) -> u32 {
        unsafe { read_volatile((self.pool.ptr::<u8>() as usize + off) as *const u32) }
    }
    fn qh_phys(&self, i: usize) -> u32 {
        (self.pool.phys() + (QH_AREA + 16 * i) as u64) as u32
    }
    fn qhw(&self, i: usize, dw: usize, v: u32) {
        self.pw(QH_AREA + 16 * i + 4 * dw, v)
    }
    fn qhr(&self, i: usize, dw: usize) -> u32 {
        self.pr(QH_AREA + 16 * i + 4 * dw)
    }
    fn td_phys(&self, i: usize) -> u32 {
        (self.pool.phys() + (TD_AREA + 32 * i) as u64) as u32
    }
    fn tdw(&self, i: usize, dw: usize, v: u32) {
        self.pw(TD_AREA + 32 * i + 4 * dw, v)
    }
    fn tdr(&self, i: usize, dw: usize) -> u32 {
        self.pr(TD_AREA + 32 * i + 4 * dw)
    }

    /// Fill a TD. `len` 0 is a zero-length packet.
    #[allow(clippy::too_many_arguments)]
    fn set_td(&self, i: usize, link: u32, low: bool, pid: u32, addr: u8, ep: u8, toggle: bool, buf: u32, len: usize, ioc: bool) {
        let maxlen = if len == 0 { 0x7FF } else { (len as u32 - 1) & 0x7FF };
        self.tdw(i, 0, link);
        self.tdw(i, 2, pid | (addr as u32) << 8 | (ep as u32 & 0xF) << 15 | (toggle as u32) << 19 | maxlen << 21);
        self.tdw(i, 3, buf);
        let spd = if pid == PID_IN { SPD } else { 0 };
        self.tdw(i, 1, 3 << 27 | (low as u32) * LS | (ioc as u32) * IOC | spd | ACTIVE);
    }

    /// Bytes a finished TD moved.
    fn td_actual(&self, i: usize) -> usize {
        ((self.tdr(i, 1) + 1) & 0x7FF) as usize
    }
    fn td_expected(&self, i: usize) -> usize {
        ((self.tdr(i, 2) >> 21) + 1) as usize & 0x7FF
    }

    // ---- ports ---------------------------------------------------------------------

    fn port_reg(&self, p: u8) -> u16 {
        PORTSC + 2 * (p as u16 - 1)
    }
    pub fn portsc(&self, p: u8) -> u32 {
        self.r16(self.port_reg(p)) as u32
    }
    fn write_port(&self, p: u8, v: u16) {
        self.w16(self.port_reg(p), v & !WC & 0x1FFF);
    }
    pub fn ports(&self) -> u8 {
        self.ports
    }
    pub fn port_connected(&self, p: u8) -> bool {
        self.portsc(p) as u16 & CCS != 0
    }
    pub fn take_connect_change(&self, p: u8) -> bool {
        let v = self.portsc(p) as u16;
        self.w16(self.port_reg(p), (v & !WC & 0x1FFF) | (v & WC));
        v & CSC != 0
    }
    pub fn take_port_changes(&mut self) -> Vec<u8> {
        let mut v = core::mem::take(&mut self.port_changes);
        v.sort_unstable();
        v.dedup();
        v
    }
    pub fn poll(&mut self) {
        for p in 1..=self.ports {
            if self.portsc(p) as u16 & CSC != 0 {
                self.port_changes.push(p);
            }
        }
    }

    /// Reset and enable a port (Linux's uhci-hub does the same steps).
    pub fn reset_port(&mut self, p: u8) -> Option<Speed> {
        let v = self.portsc(p) as u16;
        if v & CCS == 0 {
            return None;
        }
        self.write_port(p, v | PR);
        wait_until(50, || false);
        let v = self.portsc(p) as u16;
        self.write_port(p, v & !PR);
        wait_until(2, || false);
        for _ in 0..10 {
            let v = self.portsc(p) as u16;
            if v & CCS == 0 {
                return None;
            }
            if v & WC != 0 {
                self.w16(self.port_reg(p), (v & !WC & 0x1FFF) | (v & WC));
                continue;
            }
            if v & PE != 0 {
                wait_until(10, || false); // reset recovery
                return Some(if v & LSDA != 0 { Speed::Low } else { Speed::Full });
            }
            self.write_port(p, v | PE);
            wait_until(10, || false);
        }
        kprintln!("uhci {}: port {} didn't enable", self.name, p);
        None
    }

    // ---- devices -------------------------------------------------------------------

    pub fn enable_slot(&mut self) -> Result<u8, UsbError> {
        let s = (1..128).find(|&s| !self.reserved[s] && self.devs[s].is_none()).ok_or(UsbError::Failed(9))?;
        self.reserved[s] = true;
        Ok(s as u8)
    }

    pub fn disable_slot(&mut self, slot: u8) {
        let mine: Vec<usize> = self.ints.iter().filter(|e| e.slot == slot).map(|e| e.qh).collect();
        for q in mine {
            self.unlink_int(q);
        }
        self.ints.retain(|e| e.slot != slot);
        if let Some(d) = self.devs.get_mut(slot as usize) {
            *d = None;
        }
        if let Some(r) = self.reserved.get_mut(slot as usize) {
            *r = false;
        }
    }

    pub fn has_slot(&self, slot: u8) -> bool {
        matches!(self.devs.get(slot as usize), Some(Some(_)))
    }

    /// Give the device its address (its slot number).
    pub fn address_device(&mut self, slot: u8, _port: u8, _route: u32, speed: Speed, _tt: Option<(u8, u8, bool)>) -> Result<(), UsbError> {
        if !(1..128).contains(&slot) {
            return Err(UsbError::NoDevice);
        }
        let mut eps = [Ep::default(); 32];
        eps[1].mps = 8;
        self.devs[slot as usize] = Some(Dev { speed, eps });
        // SET_ADDRESS, sent to address 0.
        self.control_at(0, slot, 0x00, 5, slot as u16, 0, None)?;
        wait_until(3, || false);
        Ok(())
    }

    pub fn set_ep0_mps(&mut self, slot: u8, mps: u16) -> Result<(), UsbError> {
        let d = self.devs.get_mut(slot as usize).and_then(|d| d.as_mut()).ok_or(UsbError::NoDevice)?;
        d.eps[1].mps = mps;
        Ok(())
    }

    pub fn configure_endpoints(&mut self, slot: u8, eps: &[EpConfig], _hub: Option<u8>) -> Result<(), UsbError> {
        for ep in eps {
            {
                let d = self.devs.get_mut(slot as usize).and_then(|d| d.as_mut()).ok_or(UsbError::NoDevice)?;
                d.eps[ep.dci as usize] = Ep { mps: ep.max_packet.clamp(8, 1023), toggle: false };
            }
            if matches!(ep.kind, EpType::InterruptIn) {
                let Some(td) = (0..INT_TDS).find(|&t| !self.ints.iter().any(|e| e.td == t)) else { continue };
                let Some(qh) = (1..N_QH).find(|&q| !self.qh_used[q]) else { continue };
                self.qh_used[qh] = true;
                self.tdw(td, 1, 0);
                self.qhw(qh, 1, T);
                // Into the chain every frame starts with, ahead of the rest.
                self.qhw(qh, 0, self.pr(FRAMES));
                let link = self.qh_phys(qh) | Q;
                fence(Ordering::SeqCst);
                for f in 0..1024 {
                    self.pw(FRAMES + 4 * f, link);
                }
                self.ints.push(IntEp { slot, dci: ep.dci, qh, td, len: 0, buf: 0, pending: false });
            }
        }
        Ok(())
    }

    fn unlink_int(&mut self, q: usize) {
        let target = self.qh_phys(q) | Q;
        let next = self.qhr(q, 0);
        if self.pr(FRAMES) == target {
            fence(Ordering::SeqCst);
            for f in 0..1024 {
                self.pw(FRAMES + 4 * f, next);
            }
        } else {
            for p in 1..N_QH {
                if self.qh_used[p] && self.qhr(p, 0) == target {
                    self.qhw(p, 0, next);
                }
            }
        }
        fence(Ordering::SeqCst);
        wait_until(3, || false);
        self.qh_used[q] = false;
    }

    pub fn recover_endpoint(&mut self, slot: u8, dci: u8) -> Result<(), UsbError> {
        let d = self.devs.get_mut(slot as usize).and_then(|d| d.as_mut()).ok_or(UsbError::NoDevice)?;
        d.eps[dci as usize].toggle = false;
        Ok(())
    }

    // ---- transfers -------------------------------------------------------------------

    /// Run TDs `first..first + n` (already chained) on the control/bulk queue head and wait.
    /// Returns the bytes each moved; stops at an error or a short packet.
    fn run(&mut self, first: usize, n: usize, timeout_ms: u64) -> Result<Vec<usize>, UsbError> {
        fence(Ordering::SeqCst);
        self.qhw(0, 1, self.td_phys(first));
        let mut verdict: Option<Result<(), UsbError>> = None;
        let finished = wait_until(timeout_ms, || {
            for i in first..first + n {
                let st = self.tdr(i, 1);
                if st & ACTIVE != 0 {
                    return false;
                }
                if st & ERRORS != 0 {
                    verdict = Some(Err(if st & STALLED != 0 && st & (ERRORS & !STALLED) == 0 { UsbError::Stall } else { UsbError::Failed((st >> 16) as u8) }));
                    return true;
                }
                if self.td_actual(i) < self.td_expected(i) {
                    return true; // short packet: the rest won't come
                }
            }
            true
        });
        // Off the schedule (it's already there if every TD finished; not after an error).
        self.qhw(0, 1, T);
        fence(Ordering::SeqCst);
        if !finished {
            wait_until(2, || false);
            return Err(UsbError::Timeout);
        }
        if let Some(Err(e)) = verdict {
            wait_until(2, || false);
            return Err(e);
        }
        let mut moved = Vec::with_capacity(n);
        for i in first..first + n {
            if self.tdr(i, 1) & ACTIVE != 0 {
                break;
            }
            moved.push(self.td_actual(i));
            if self.td_actual(i) < self.td_expected(i) {
                break;
            }
        }
        Ok(moved)
    }

    /// Control transfer to address `addr` using the endpoint settings of `slot`.
    #[allow(clippy::too_many_arguments)]
    fn control_at(&mut self, addr: u8, slot: u8, request_type: u8, request: u8, value: u16, index: u16, data: Option<(&Dma, usize)>) -> Result<usize, UsbError> {
        let d = self.devs.get(slot as usize).and_then(|d| d.as_ref()).ok_or(UsbError::NoDevice)?;
        let (low, mps) = (d.speed == Speed::Low, d.eps[1].mps.max(8) as usize);
        let dir_in = request_type & 0x80 != 0;
        let len = data.map(|(_, l)| l).unwrap_or(0).min(BOUNCE);
        let setup = [request_type, request, value as u8, (value >> 8) as u8, index as u8, (index >> 8) as u8, len as u8, (len >> 8) as u8];
        for (k, b) in setup.iter().enumerate() {
            unsafe { write_volatile((self.pool.ptr::<u8>() as usize + SETUP_AREA + k) as *mut u8, *b) };
        }
        if let (Some((buf, _)), false) = (data, dir_in) {
            crate::hc::copy_in(&mut self.bounce, buf.phys(), len);
        }
        let packets = len.div_ceil(mps);
        let n = 2 + packets;
        let first = INT_TDS;
        if first + n > N_TD {
            return Err(UsbError::Failed(8));
        }
        let link = |u: &Uhci, i: usize| u.td_phys(i + 1) | VF;
        self.set_td(first, link(self, first), low, PID_SETUP, addr, 0, false, (self.pool.phys() + SETUP_AREA as u64) as u32, 8, false);
        let pid = if dir_in { PID_IN } else { PID_OUT };
        for k in 0..packets {
            let l = (len - k * mps).min(mps);
            let i = first + 1 + k;
            self.set_td(i, link(self, i), low, pid, addr, 0, k % 2 == 0, self.bounce.phys() as u32 + (k * mps) as u32, l, false);
        }
        let status = if dir_in && len > 0 { PID_OUT } else { PID_IN };
        let last = first + n - 1;
        self.set_td(last, T, low, status, addr, 0, true, 0, 0, true);
        let moved = self.run(first, n, 1000)?;
        // A short data packet stops the queue before the status stage: send that on its own.
        if self.tdr(last, 1) & ACTIVE != 0 {
            self.run(last, 1, 1000)?;
        }
        let got: usize = moved.iter().skip(1).take(packets).sum();
        if let (Some((buf, _)), true) = (data, dir_in) {
            crate::hc::copy_out(&self.bounce, buf.phys(), got.min(len));
        }
        Ok(if dir_in { got } else { len })
    }

    pub fn control(&mut self, slot: u8, request_type: u8, request: u8, value: u16, index: u16, data: Option<(&Dma, usize)>) -> Result<usize, UsbError> {
        self.control_at(slot, slot, request_type, request, value, index, data)
    }

    /// Bulk transfer and wait, through the low buffer a piece at a time. Returns the bytes
    /// moved (a short packet ends it).
    pub fn bulk(&mut self, slot: u8, dci: u8, buf: u64, len: usize, timeout_ms: u64) -> Result<usize, UsbError> {
        let d = self.devs.get(slot as usize).and_then(|d| d.as_ref()).ok_or(UsbError::NoDevice)?;
        let (low, ep) = (d.speed == Speed::Low, d.eps[dci as usize]);
        let mps = ep.mps.max(8) as usize;
        let dir_in = dci & 1 == 1;
        let pid = if dir_in { PID_IN } else { PID_OUT };
        let mut toggle = ep.toggle;
        let mut done = 0;
        loop {
            let piece = (len - done).min(BOUNCE / mps * mps);
            if !dir_in {
                crate::hc::copy_in(&mut self.bounce, buf + done as u64, piece);
            }
            let packets = piece.div_ceil(mps).max(1);
            let first = INT_TDS;
            for k in 0..packets {
                let l = piece.saturating_sub(k * mps).min(mps);
                let i = first + k;
                let link = if k + 1 < packets { self.td_phys(i + 1) | VF } else { T };
                self.set_td(i, link, low, pid, slot, dci / 2, toggle ^ (k % 2 == 1), self.bounce.phys() as u32 + (k * mps) as u32, l, k + 1 == packets);
            }
            let r = self.run(first, packets, timeout_ms);
            let moved = match r {
                Ok(m) => m,
                Err(e) => {
                    // Packets that went through still count for the toggle.
                    let ok = (first..first + packets).take_while(|&i| self.tdr(i, 1) & (ACTIVE | ERRORS) == 0).count();
                    toggle ^= ok % 2 == 1;
                    self.set_toggle(slot, dci, toggle);
                    return Err(e);
                }
            };
            toggle ^= moved.len() % 2 == 1;
            let got: usize = moved.iter().sum();
            if dir_in {
                crate::hc::copy_out(&self.bounce, buf + done as u64, got);
            }
            done += got;
            if got < piece || done >= len {
                break;
            }
        }
        self.set_toggle(slot, dci, toggle);
        Ok(done)
    }

    fn set_toggle(&mut self, slot: u8, dci: u8, t: bool) {
        if let Some(Some(d)) = self.devs.get_mut(slot as usize) {
            d.eps[dci as usize].toggle = t;
        }
    }

    /// Start an interrupt IN transfer; `take_completion` collects it.
    pub fn queue(&mut self, slot: u8, dci: u8, buf: u64, len: usize) -> Result<(), UsbError> {
        let k = self.ints.iter().position(|e| e.slot == slot && e.dci == dci).ok_or(UsbError::NoDevice)?;
        let d = self.devs.get(slot as usize).and_then(|d| d.as_ref()).ok_or(UsbError::NoDevice)?;
        let (low, toggle) = (d.speed == Speed::Low, d.eps[dci as usize].toggle);
        let len = len.min(64);
        let (td, qh) = (self.ints[k].td, self.ints[k].qh);
        let at = (self.pool.phys() + (INT_BUF_AREA + 64 * td) as u64) as u32;
        self.set_td(td, T, low, PID_IN, slot, dci / 2, toggle, at, len, true);
        fence(Ordering::SeqCst);
        self.qhw(qh, 1, self.td_phys(td));
        let e = &mut self.ints[k];
        e.len = len;
        e.buf = buf;
        e.pending = true;
        Ok(())
    }

    pub fn take_completion(&mut self, slot: u8, dci: u8) -> Option<Completion> {
        let k = self.ints.iter().position(|e| e.slot == slot && e.dci == dci && e.pending)?;
        let td = self.ints[k].td;
        let st = self.tdr(td, 1);
        if st & ACTIVE != 0 {
            return None;
        }
        self.ints[k].pending = false;
        let (len, buf) = (self.ints[k].len, self.ints[k].buf);
        if st & ERRORS != 0 {
            let code = if st & STALLED != 0 { 6 } else { 4 };
            return Some(Completion { slot, dci, code, residual: len as u32, trb: 0 });
        }
        let got = self.td_actual(td).min(len);
        let t = self.devs.get(slot as usize).and_then(|d| d.as_ref()).map(|d| d.eps[dci as usize].toggle).unwrap_or(false);
        self.set_toggle(slot, dci, !t);
        unsafe {
            let src = (self.pool.ptr::<u8>() as usize + INT_BUF_AREA + 64 * td) as *const u8;
            core::ptr::copy_nonoverlapping(src, crate::hc::virt(buf), got);
        }
        let code = if got == len { CC_SUCCESS } else { CC_SHORT };
        Some(Completion { slot, dci, code, residual: (len - got) as u32, trb: 0 })
    }

    pub fn shutdown(&mut self) {
        self.w16(USBCMD, 0);
        wait_until(20, || self.r16(USBSTS) & (1 << 5) != 0);
        kprintln!("uhci {}: stopped for power off", self.name);
    }
}
