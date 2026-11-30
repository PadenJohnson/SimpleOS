//! I2C controllers: the Synopsys DesignWare block every Intel laptop (LPSS, on PCI) and AMD
//! laptop (AMDI0010, at a fixed address) uses for its touchpad and touch screen. Polled, as
//! a bus master, at the speed and timing the firmware gives (`FMCN`).

use alloc::format;
use alloc::string::String;
use core::ptr::{read_volatile, write_volatile};

use crate::laptop::I2cController;

const CON: u64 = 0x00;
const TAR: u64 = 0x04;
const DATA_CMD: u64 = 0x10;
const FS_HCNT: u64 = 0x1C;
const FS_LCNT: u64 = 0x20;
const SS_HCNT: u64 = 0x14;
const SS_LCNT: u64 = 0x18;
const INTR_MASK: u64 = 0x30;
const RAW_INTR: u64 = 0x34;
const RX_TL: u64 = 0x38;
const TX_TL: u64 = 0x3C;
const CLR_INTR: u64 = 0x40;
const CLR_TX_ABRT: u64 = 0x54;
const ENABLE: u64 = 0x6C;
const STATUS: u64 = 0x70;
const SDA_HOLD: u64 = 0x7C;
const ABRT_SOURCE: u64 = 0x80;
const ENABLE_STATUS: u64 = 0x9C;
const PARAM_1: u64 = 0xF4;
const COMP_TYPE: u64 = 0xFC;

const CMD_READ: u32 = 1 << 8;
const CMD_STOP: u32 = 1 << 9;
const CMD_RESTART: u32 = 1 << 10;
const ST_TFNF: u32 = 1 << 1;
const ST_RFNE: u32 = 1 << 3;
const ST_MST_ACTIVITY: u32 = 1 << 5;
const INTR_TX_ABRT: u32 = 1 << 6;
const INTR_STOP: u32 = 1 << 9;

pub struct Bus {
    base: u64,
    rx_depth: usize,
}

fn now_us() -> u64 {
    crate::cpu::now_us()
}

impl Bus {
    fn r(&self, off: u64) -> u32 {
        unsafe { read_volatile((self.base + off) as *const u32) }
    }
    fn w(&self, off: u64, v: u32) {
        unsafe { write_volatile((self.base + off) as *mut u32, v) }
    }

    /// Find the controller's registers and set it up to talk to `address`.
    pub fn open(c: &I2cController, address: u16) -> Result<Bus, String> {
        let (phys, intel) = find(c).ok_or_else(|| format!("{}: its registers can't be found", c.path))?;
        let base = crate::memory::map_mmio(phys, 0x1000);
        let mut bus = Bus { base, rx_depth: 16 };
        if intel {
            // Intel LPSS: take the controller (and its DMA) out of reset, clock on.
            bus.w(0x204, 0x7);
            let clk = bus.r(0x200);
            if clk & 1 == 0 {
                bus.w(0x200, clk | 1);
            }
        }
        let t = bus.r(COMP_TYPE);
        if t != 0x4457_0140 {
            return Err(format!("{}: not a DesignWare I2C controller ({:#x})", c.path, t));
        }
        bus.rx_depth = ((bus.r(PARAM_1) >> 8) & 0xFF) as usize + 1;
        bus.disable();
        // Master, 7-bit addresses, restarts allowed, no slave; fast mode when there's timing
        // for it, else standard.
        let fast = c.fast.or(if c.standard.is_none() { Some((72, 156, 28)) } else { None });
        if let Some((h, l, hold)) = fast {
            bus.w(FS_HCNT, h as u32);
            bus.w(FS_LCNT, l as u32);
            if hold != 0 {
                bus.w(SDA_HOLD, hold as u32);
            }
            bus.w(CON, 1 | 2 << 1 | 1 << 5 | 1 << 6);
        } else if let Some((h, l, hold)) = c.standard {
            bus.w(SS_HCNT, h as u32);
            bus.w(SS_LCNT, l as u32);
            if hold != 0 {
                bus.w(SDA_HOLD, hold as u32);
            }
            bus.w(CON, 1 | 1 << 1 | 1 << 5 | 1 << 6);
        }
        bus.w(TAR, address as u32 & 0x3FF);
        bus.w(INTR_MASK, 0);
        bus.w(RX_TL, 0);
        bus.w(TX_TL, 0);
        bus.w(ENABLE, 1);
        let start = now_us();
        while bus.r(ENABLE_STATUS) & 1 == 0 {
            if now_us() > start + 10_000 {
                return Err(format!("{}: the controller won't switch on", c.path));
            }
        }
        kprintln!("i2c: {} ready (FIFO {}, device {:#x}, {})", c.path, bus.rx_depth, address, if fast.is_some() { "400 kHz" } else { "100 kHz" });
        Ok(bus)
    }

    fn disable(&self) {
        self.w(ENABLE, 0);
        let start = now_us();
        while self.r(ENABLE_STATUS) & 1 != 0 && now_us() < start + 10_000 {}
    }

    /// Write `out`, then read `inp` (with a repeated start between), ending with a stop.
    /// Err: the device didn't answer (or the bus is stuck).
    pub fn xfer(&mut self, out: &[u8], inp: &mut [u8]) -> Result<(), u32> {
        self.r(CLR_INTR);
        self.r(CLR_TX_ABRT);
        let deadline = now_us() + 20_000 + (out.len() + inp.len()) as u64 * 50;
        let total_cmds = out.len() + inp.len();
        let (mut sent, mut got) = (0usize, 0usize);
        while got < inp.len() || sent < total_cmds {
            if self.r(RAW_INTR) & INTR_TX_ABRT != 0 {
                let why = self.r(ABRT_SOURCE);
                self.r(CLR_TX_ABRT);
                return Err(why | 0x8000_0000);
            }
            if now_us() > deadline {
                return Err(self.r(STATUS));
            }
            let st = self.r(STATUS);
            // Room to send, and not more reads asked for than the receive FIFO holds.
            if sent < total_cmds && st & ST_TFNF != 0 && (sent < out.len() || sent - out.len() - got < self.rx_depth) {
                let last = sent + 1 == total_cmds;
                let mut cmd = if sent < out.len() { out[sent] as u32 } else { CMD_READ };
                if sent == out.len() && !out.is_empty() && sent < total_cmds && cmd & CMD_READ != 0 {
                    cmd |= CMD_RESTART;
                }
                if last {
                    cmd |= CMD_STOP;
                }
                self.w(DATA_CMD, cmd);
                sent += 1;
                continue;
            }
            if st & ST_RFNE != 0 && got < inp.len() {
                inp[got] = self.r(DATA_CMD) as u8;
                got += 1;
            }
        }
        // Wait for the stop.
        while self.r(RAW_INTR) & INTR_STOP == 0 && self.r(STATUS) & ST_MST_ACTIVITY != 0 {
            if now_us() > deadline {
                break;
            }
        }
        if self.r(RAW_INTR) & INTR_TX_ABRT != 0 {
            let why = self.r(ABRT_SOURCE);
            self.r(CLR_TX_ABRT);
            return Err(why | 0x8000_0000);
        }
        self.r(CLR_INTR);
        Ok(())
    }
}

/// Where a controller's registers are, and whether it's Intel's LPSS kind.
fn find(c: &I2cController) -> Option<(u64, bool)> {
    let devices = crate::pci::scan();
    let pci_at = |dev: u8, func: u8| devices.iter().find(|d| d.bus == 0 && d.dev == dev && d.func == func).cloned();
    // On PCI, by _ADR; or an Intel controller in "ACPI mode" whose address the tables don't
    // give: I2C0-3 are 00:15.0-3 and I2C4-5 00:19.0-1 on every Intel chipset since 2015.
    let mut dev = c.pci.and_then(|(d, f)| pci_at(d, f));
    if dev.is_none() && c.mmio.is_none_or(|m| m.0 == 0) {
        let n = c.path.trim_end_matches('_').chars().last().and_then(|ch| ch.to_digit(10))? as u8;
        dev = if n < 4 { pci_at(0x15, n) } else { pci_at(0x19, n - 4) };
    }
    if let Some(d) = dev {
        // Wake it (D0), memory and bus mastering on.
        let mut cap = (d.read(0x34) & 0xFC) as u8;
        while cap != 0 {
            let v = d.read(cap);
            if v & 0xFF == 1 {
                let pm = d.read(cap + 4);
                if pm & 3 != 0 {
                    d.write(cap + 4, pm & !3);
                }
                break;
            }
            cap = ((v >> 8) & 0xFC) as u8;
        }
        d.enable();
        let (bar, _) = d.bar(0)?;
        return (bar != 0).then_some((bar, d.vendor == 0x8086));
    }
    let (base, _) = c.mmio.filter(|m| m.0 != 0)?;
    Some((base, c.hid.as_deref().is_some_and(|h| h.starts_with("INT") || h.starts_with("8086"))))
}
