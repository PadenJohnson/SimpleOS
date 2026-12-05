//! Intel's Wi-Fi chips of the "6000" family (the Centrino Advanced-N 6205 in Dell's Latitude
//! E6530 and many other 2011 to 2013 laptops, and the Centrino Advanced-N 6200 and Ultimate-N
//! 6300 before it), as Linux's iwlwifi drives them in its "DVM" part, as a `wifi::Radio`.
//! (Their relations that share the aerials with Bluetooth, the 6230, 1030, 2200 and 2230,
//! need more commands than these, and the 6250 a setting more: not yet.)
//! The station above it (`wifi::sta`) does everything else in software: looking for
//! networks, joining, WPA2, encryption. This only has to tune the radio and carry 802.11
//! frames.
//!
//! The chip runs firmware of Intel's (linux-firmware's iwlwifi-6000g2a-6.ucode, on the
//! Solon stick in "firmware"), loaded twice at each start: first an image that measures the
//! radio (calibrations), whose results are kept, then the image that runs it, which is given
//! them. Everything after that is commands to the firmware over a ring of descriptors in
//! memory (and its answers over another), and frames the same way.
//!
//! The order of things and the registers follow Linux's iwlwifi (pcie/trans.c, rx.c, tx.c,
//! dvm/ucode.c, main.c, rxon.c, sta.c, tx.c), which is dual-licensed GPL/BSD. *Written
//! without one of these chips to try it on*: every step says in the log how it went
//! ("wifi: ..."), which is what to look at when it doesn't work.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::memory::Dma;
use crate::pci;
use crate::wifi::{Bss, Mac, Radio};

// ---- registers --------------------------------------------------------------------------------

const CSR_HW_IF_CONFIG_REG: usize = 0x000;
const CSR_INT: usize = 0x008;
const CSR_INT_MASK: usize = 0x00C;
const CSR_FH_INT_STATUS: usize = 0x010;
const CSR_RESET: usize = 0x020;
const CSR_GP_CNTRL: usize = 0x024;
const CSR_HW_REV: usize = 0x028;
const CSR_EEPROM_REG: usize = 0x02C;
const CSR_EEPROM_GP: usize = 0x030;
const CSR_OTP_GP_REG: usize = 0x034;
const CSR_GIO_REG: usize = 0x03C;
const CSR_GP_DRIVER_REG: usize = 0x050;
const CSR_UCODE_DRV_GP1_CLR: usize = 0x05C;
const CSR_MBOX_SET_REG: usize = 0x088;
const CSR_GIO_CHICKEN_BITS: usize = 0x100;
const CSR_DBG_HPET_MEM_REG: usize = 0x240;
const CSR_DBG_LINK_PWR_MGMT_REG: usize = 0x250;
const HBUS_TARG_MEM_RADDR: usize = 0x40C;
const HBUS_TARG_MEM_WADDR: usize = 0x410;
const HBUS_TARG_MEM_WDAT: usize = 0x418;
const HBUS_TARG_MEM_RDAT: usize = 0x41C;
const HBUS_TARG_PRPH_WADDR: usize = 0x444;
const HBUS_TARG_PRPH_RADDR: usize = 0x448;
const HBUS_TARG_PRPH_WDAT: usize = 0x44C;
const HBUS_TARG_PRPH_RDAT: usize = 0x450;
const HBUS_TARG_WRPTR: usize = 0x460;

const FH_KW_MEM_ADDR_REG: usize = 0x197C;
const FH_RSCSR_CHNL0_STTS_WPTR_REG: usize = 0x1BC0;
const FH_RSCSR_CHNL0_RBDCB_BASE_REG: usize = 0x1BC4;
const FH_RSCSR_CHNL0_WPTR: usize = 0x1BC8;
const FH_RSCSR_CHNL0_RDPTR: usize = 0x1BCC;
const FH_MEM_RCSR_CHNL0_CONFIG_REG: usize = 0x1C00;
const FH_MEM_RCSR_CHNL0_RBDCB_WPTR: usize = 0x1C08;
const FH_MEM_RCSR_CHNL0_FLUSH_RB_REQ: usize = 0x1C10;
const FH_MEM_RSSR_RX_STATUS_REG: usize = 0x1C44;
const FH_TFDIB_LOWER_BOUND: usize = 0x1900;
const FH_TCSR_LOWER_BOUND: usize = 0x1D00;
const FH_TSSR_TX_STATUS_REG: usize = 0x1EB0;
const FH_TX_CHICKEN_BITS_REG: usize = 0x1E98;
const FH_SRVC_CHNL: usize = 9;
const FH_SRVC_LOWER_BOUND: usize = 0x19C8;

fn fh_cbbc(q: usize) -> usize {
    if q < 16 { 0x19D0 + 4 * q } else { 0x1BF0 + 4 * (q - 16) }
}
fn fh_tcsr_config(ch: usize) -> usize {
    FH_TCSR_LOWER_BOUND + 0x20 * ch
}
fn fh_tcsr_buf_sts(ch: usize) -> usize {
    FH_TCSR_LOWER_BOUND + 0x20 * ch + 0x8
}

// Bits.
const NIC_READY: u32 = 0x0040_0000;
const PREPARE: u32 = 0x0800_0000;
const HAP_WAKE_L1A: u32 = 0x0008_0000;
const EEPROM_OWN_SEM: u32 = 0x0020_0000;
const MAC_SI: u32 = 0x100;
const RADIO_SI: u32 = 0x200;
const MAC_CLOCK_READY: u32 = 0x1;
const INIT_DONE: u32 = 0x4;
const MAC_ACCESS_REQ: u32 = 0x8;
const GOING_TO_SLEEP: u32 = 0x10;
const HW_RF_KILL_SW: u32 = 0x0800_0000;
const STOP_MASTER: u32 = 0x200;
const MASTER_DISABLED: u32 = 0x100;
const SW_RESET: u32 = 0x80;
const INT_FH_TX: u32 = 1 << 27;
/// FH_RX, HW_ERR, RX_PERIODIC, FH_TX, SW_ERR, RF_KILL, SW_RX, WAKEUP, ALIVE.
const INT_SET_MASK: u32 = 1 << 31 | 1 << 29 | 1 << 28 | 1 << 27 | 1 << 25 | 1 << 7 | 1 << 3 | 1 << 1 | 1;
const INT_SW_ERR: u32 = 1 << 25;
const INT_HW_ERR: u32 = 1 << 29;

// Inside the chip ("periphery" registers).
const APMG_CLK_EN_REG: u32 = 0x3004;
const APMG_CLK_DIS_REG: u32 = 0x3008;
const APMG_PS_CTRL_REG: u32 = 0x300C;
const APMG_PCIDEV_STT_REG: u32 = 0x3010;
const APMG_RTC_INT_STT_REG: u32 = 0x301C;
const SCD_BASE: u32 = 0xA02C00;
const SCD_SRAM_BASE_ADDR: u32 = SCD_BASE;
const SCD_DRAM_BASE_ADDR: u32 = SCD_BASE + 0x8;
const SCD_TXFACT: u32 = SCD_BASE + 0x10;
const SCD_QUEUECHAIN_SEL: u32 = SCD_BASE + 0xE8;
const SCD_CHAINEXT_EN: u32 = SCD_BASE + 0x244;
const SCD_AGGR_SEL: u32 = SCD_BASE + 0x248;
fn scd_queue_rdptr(q: u32) -> u32 {
    SCD_BASE + 0x68 + q * 4
}
fn scd_queue_status(q: u32) -> u32 {
    SCD_BASE + 0x10C + q * 4
}

// Commands and notifications.
const REPLY_ALIVE: u8 = 0x01;
const REPLY_ERROR: u8 = 0x02;
const REPLY_RXON: u8 = 0x10;
const REPLY_QOS_PARAM: u8 = 0x13;
const REPLY_RXON_TIMING: u8 = 0x14;
const REPLY_ADD_STA: u8 = 0x18;
const REPLY_TX: u8 = 0x1C;
const REPLY_TX_LINK_QUALITY_CMD: u8 = 0x4E;
const COEX_PRIORITY_TABLE_CMD: u8 = 0x5A;
const CALIBRATION_CFG_CMD: u8 = 0x65;
const CALIBRATION_RES_NOTIFICATION: u8 = 0x66;
const CALIBRATION_COMPLETE_NOTIFICATION: u8 = 0x67;
const POWER_TABLE_CMD: u8 = 0x77;
const REPLY_TX_POWER_DBM_CMD: u8 = 0x95;
const TX_ANT_CONFIGURATION_CMD: u8 = 0x98;
const CARD_STATE_NOTIFICATION: u8 = 0xA1;
const REPLY_CT_KILL_CONFIG_CMD: u8 = 0xA4;
const REPLY_PHY_CALIBRATION_CMD: u8 = 0xB0;
const REPLY_RX_PHY_CMD: u8 = 0xC0;
const REPLY_RX_MPDU_CMD: u8 = 0xC1;

/// Queues: four for data (the default queue-to-FIFO map: voice, video, best effort,
/// background), and the one for commands.
const CMD_QUEUE: usize = 4;
const DATA_QUEUE: usize = 2;
const QUEUES: usize = 5;
const ALL_QUEUES: usize = 20;
const QUEUE_FIFOS: [u32; 4] = [3, 2, 1, 0];
const CMD_FIFO: u32 = 7;
const RING: usize = 256;
const RB_SIZE: usize = 4096;
const CMD_SLOT: usize = 2048;
const HDR_SLOT: usize = 128;
const BODY_SLOT: usize = 2560;
const AP_STA: u8 = 0;
const BCAST_STA: u8 = 15;

const ANT_A: u8 = 1;

/// The firmware's two images (init: the calibrations; runtime: everything else).
struct Firmware {
    init: (Vec<u8>, Vec<u8>),
    run: (Vec<u8>, Vec<u8>),
    version: u32,
}

/// The firmware file's sections (Intel's "TLV" format, or the older one: the sizes of the
/// five images, then the images).
fn parse_firmware(d: &[u8]) -> Result<Firmware, String> {
    if d.len() >= 28 && d[..4] != [0; 4] {
        let version = le32(d, 0);
        let api = (version >> 8) & 0xFF;
        let head = if api <= 2 { 24 } else { 28 };
        let size = |k: usize| le32(d, head - 20 + 4 * k) as usize;
        let mut at = head;
        let mut take = |n: usize| -> Option<Vec<u8>> {
            let v = d.get(at..at + n)?.to_vec();
            at += n;
            Some(v)
        };
        let (Some(i), Some(da), Some(ii), Some(id)) = (take(size(0)), take(size(1)), take(size(2)), take(size(3))) else {
            return Err(String::from("the firmware file is cut short"));
        };
        if i.is_empty() || da.is_empty() {
            return Err(String::from("the firmware file has no runtime image"));
        }
        return Ok(Firmware { init: (ii, id), run: (i, da), version });
    }
    if d.len() < 88 || d[..4] != [0; 4] || u32::from_le_bytes([d[4], d[5], d[6], d[7]]) != 0x0A4C_5749 {
        return Err(String::from("the firmware file isn't in the format expected"));
    }
    let version = u32::from_le_bytes([d[72], d[73], d[74], d[75]]);
    let mut fw = Firmware { init: (Vec::new(), Vec::new()), run: (Vec::new(), Vec::new()), version };
    let mut at = 88;
    while at + 8 <= d.len() {
        let t = u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]) & 0xFFFF;
        let l = u32::from_le_bytes([d[at + 4], d[at + 5], d[at + 6], d[at + 7]]) as usize;
        let Some(v) = d.get(at + 8..at + 8 + l) else { break };
        match t {
            1 => fw.run.0 = v.to_vec(),
            2 => fw.run.1 = v.to_vec(),
            3 => fw.init.0 = v.to_vec(),
            4 => fw.init.1 = v.to_vec(),
            _ => {}
        }
        at += 8 + ((l + 3) & !3);
    }
    if fw.run.0.is_empty() || fw.run.1.is_empty() {
        return Err(String::from("the firmware file has no runtime image"));
    }
    Ok(fw)
}

fn le16(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}
fn le32(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

fn zero(d: &Dma) {
    unsafe { core::ptr::write_bytes(d.ptr::<u8>(), 0, d.len()) };
}

fn now_us() -> u64 {
    crate::cpu::now_us()
}

/// What the chip's own memory (OTP) says about it.
struct Nvm {
    mac: Mac,
    tx_ant: u8,
    rx_ant: u8,
    radio_cfg: u16,
    xtal: [u16; 2],
    raw_temp: u16,
    /// Channels allowed here, with their flags (valid, active scanning allowed, radar).
    channels: Vec<(u8, u8)>,
}

pub struct Iwl {
    regs: u64,
    pub name: String,
    device: u16,
    hw_rev: u32,
    nvm: Nvm,
    fw: Firmware,
    /// Calibration results from the init image, given to the runtime image (op code, the
    /// whole command).
    calib: Vec<(u8, Vec<u8>)>,
    calib_done: bool,
    rx_bd: Dma,
    rx_buf: Dma,
    rb_stts: Dma,
    rx_read: usize,
    kw: Dma,
    bc: Dma,
    tfd: Vec<Dma>,
    cmd_buf: Dma,
    hdr_buf: Dma,
    body_buf: Dma,
    chunk: Dma,
    wptr: [usize; QUEUES],
    rptr: [usize; QUEUES],
    scd_base: u32,
    replies: VecDeque<(u8, u16, Vec<u8>)>,
    frames: VecDeque<(Vec<u8>, i8)>,
    rssi: i8,
    alive: Option<u32>,
    /// Where the radio is: its channel, the access point it's set up for (and the
    /// association ID once associated).
    channel: u8,
    joined: Option<(Bss, u16)>,
    dead: bool,
    pub tx_ok: u32,
    pub tx_failed: u32,
    pub rx_frames: u32,
}

/// Which chips this is for, by PCI device number, and what they're called.
pub fn model(vendor: u16, device: u16) -> Option<&'static str> {
    if vendor != 0x8086 {
        return None;
    }
    Some(match device {
        0x0082 | 0x0085 => "Centrino Advanced-N 6205",
        0x422B | 0x4238 => "Centrino Ultimate-N 6300",
        0x422C | 0x4239 => "Centrino Advanced-N 6200",
        _ => return None,
    })
}

/// The 6200: aerials B and C only, of a kind its firmware is told.
fn is_6200(device: u16) -> bool {
    matches!(device, 0x422C | 0x4239)
}

/// The 6205 (Linux's "6005" family): its firmware wants the radio's temperature sensor's
/// offset.
fn is_6205(device: u16) -> bool {
    matches!(device, 0x0082 | 0x0085)
}

/// The firmware file each wants (in linux-firmware, so on the stick in "firmware").
pub fn firmware_name(device: u16) -> &'static str {
    if is_6205(device) { "intel/iwlwifi/iwlwifi-6000g2a-6.ucode" } else { "intel/iwlwifi/iwlwifi-6000-4.ucode" }
}

impl Iwl {
    // ---- register access -------------------------------------------------------------------

    fn r(&self, off: usize) -> u32 {
        unsafe { core::ptr::read_volatile((self.regs + off as u64) as *const u32) }
    }
    fn w(&self, off: usize, v: u32) {
        unsafe { core::ptr::write_volatile((self.regs + off as u64) as *mut u32, v) }
    }
    fn set(&self, off: usize, bits: u32) {
        self.w(off, self.r(off) | bits);
    }
    fn clear(&self, off: usize, bits: u32) {
        self.w(off, self.r(off) & !bits);
    }
    /// Wait (up to `us` microseconds) until the bits in `mask` of a register read `value`.
    fn poll(&self, off: usize, mask: u32, value: u32, us: u64) -> bool {
        let end = now_us() + us;
        loop {
            if self.r(off) & mask == value & mask {
                return true;
            }
            if now_us() > end {
                return false;
            }
            core::hint::spin_loop();
        }
    }
    fn prph_r(&self, a: u32) -> u32 {
        self.w(HBUS_TARG_PRPH_RADDR, (a & 0x000F_FFFF) | 3 << 24);
        self.r(HBUS_TARG_PRPH_RDAT)
    }
    fn prph_w(&self, a: u32, v: u32) {
        self.w(HBUS_TARG_PRPH_WADDR, (a & 0x000F_FFFF) | 3 << 24);
        self.w(HBUS_TARG_PRPH_WDAT, v);
    }
    fn prph_set(&self, a: u32, bits: u32) {
        self.prph_w(a, self.prph_r(a) | bits);
    }
    fn prph_clear(&self, a: u32, bits: u32) {
        self.prph_w(a, self.prph_r(a) & !bits);
    }
    fn mem_w(&self, addr: u32, vals: &[u32]) {
        self.w(HBUS_TARG_MEM_WADDR, addr);
        for &v in vals {
            self.w(HBUS_TARG_MEM_WDAT, v);
        }
    }
    fn mem_r(&self, addr: u32, n: usize) -> Vec<u32> {
        self.w(HBUS_TARG_MEM_RADDR, addr);
        (0..n).map(|_| self.r(HBUS_TARG_MEM_RDAT)).collect()
    }
    /// Keep the chip awake and its insides reachable (Solon never lets it doze).
    fn grab(&self) -> bool {
        self.set(CSR_GP_CNTRL, MAC_ACCESS_REQ);
        self.poll(CSR_GP_CNTRL, MAC_CLOCK_READY | GOING_TO_SLEEP, MAC_CLOCK_READY, 15_000)
    }

    // ---- starting and stopping --------------------------------------------------------------

    /// The chip answers to its driver (and not to the management engine).
    fn prepare(&self) -> bool {
        let ready = |s: &Self| {
            s.set(CSR_HW_IF_CONFIG_REG, NIC_READY);
            let ok = s.poll(CSR_HW_IF_CONFIG_REG, NIC_READY, NIC_READY, 50);
            if ok {
                s.set(CSR_MBOX_SET_REG, 1 << 5);
            }
            ok
        };
        if ready(self) {
            return true;
        }
        self.set(CSR_DBG_LINK_PWR_MGMT_REG, 0x8000_0000);
        crate::interrupts::sleep_ms(2);
        for _ in 0..10 {
            self.set(CSR_HW_IF_CONFIG_REG, PREPARE);
            let end = now_us() + 150_000;
            while now_us() < end {
                if ready(self) {
                    return true;
                }
                crate::interrupts::sleep_ms(1);
            }
            crate::interrupts::sleep_ms(25);
        }
        false
    }

    /// The chip's basic power and clocks (Linux's apm_init).
    fn apm_init(&self) -> bool {
        self.set(CSR_GIO_CHICKEN_BITS, 0x2000_0000);
        self.set(CSR_GIO_CHICKEN_BITS, 0x0080_0000);
        self.set(CSR_DBG_HPET_MEM_REG, 0xFFFF_0000);
        self.set(CSR_HW_IF_CONFIG_REG, HAP_WAKE_L1A);
        self.set(CSR_GIO_REG, 0x2);
        self.set(CSR_GP_CNTRL, INIT_DONE);
        if !self.poll(CSR_GP_CNTRL, MAC_CLOCK_READY, MAC_CLOCK_READY, 25_000) {
            return false;
        }
        if !self.grab() {
            return false;
        }
        self.prph_w(APMG_CLK_EN_REG, 0x200);
        crate::interrupts::sleep_ms(1);
        self.prph_set(APMG_PCIDEV_STT_REG, 0x800);
        self.prph_w(APMG_RTC_INT_STT_REG, 0x1000_0000);
        true
    }

    fn stop(&mut self) {
        self.w(CSR_INT_MASK, 0);
        // Transmit side: the scheduler's FIFOs, then the DMA channels.
        self.prph_w(SCD_TXFACT, 0);
        for ch in 0..8 {
            self.w(fh_tcsr_config(ch), 0);
        }
        self.poll(FH_TSSR_TX_STATUS_REG, 0xFF << 16, 0xFF << 16, 5000);
        // Receive side.
        self.w(FH_MEM_RCSR_CHNL0_CONFIG_REG, 0);
        self.poll(FH_MEM_RSSR_RX_STATUS_REG, 0x0100_0000, 0x0100_0000, 1000);
        self.prph_w(APMG_CLK_DIS_REG, 0x200);
        crate::interrupts::sleep_ms(1);
        self.clear(CSR_GP_CNTRL, MAC_ACCESS_REQ);
        // Bus master off, then the whole chip reset.
        self.set(CSR_RESET, STOP_MASTER);
        self.poll(CSR_RESET, MASTER_DISABLED, MASTER_DISABLED, 100);
        self.set(CSR_RESET, SW_RESET);
        crate::interrupts::sleep_ms(6);
        self.clear(CSR_GP_CNTRL, INIT_DONE);
        self.prepare();
        self.w(CSR_INT, 0xFFFF_FFFF);
        self.alive = None;
    }

    // ---- the chip's own memory ----------------------------------------------------------------

    fn read_nvm(&self) -> Result<Vec<u8>, String> {
        let otp = self.r(CSR_OTP_GP_REG) & 0x0001_0000 != 0;
        let gp = self.r(CSR_EEPROM_GP) & 7;
        if gp == 0 {
            return Err(format!("its memory's signature is bad (EEPROM_GP {:#x})", self.r(CSR_EEPROM_GP)));
        }
        let mut sem = false;
        for _ in 0..1000 {
            self.set(CSR_HW_IF_CONFIG_REG, EEPROM_OWN_SEM);
            if self.poll(CSR_HW_IF_CONFIG_REG, EEPROM_OWN_SEM, EEPROM_OWN_SEM, 10) {
                sem = true;
                break;
            }
        }
        if !sem {
            return Err(String::from("its memory couldn't be claimed"));
        }
        if otp {
            // Reset the OTP's reader, then read in absolute addresses.
            self.prph_set(APMG_PS_CTRL_REG, 0x0400_0000);
            crate::interrupts::sleep_ms(1);
            self.prph_clear(APMG_PS_CTRL_REG, 0x0400_0000);
            self.set(CSR_DBG_LINK_PWR_MGMT_REG, 0x8000_0000);
            self.w(CSR_EEPROM_GP, self.r(CSR_EEPROM_GP) & !0x180);
            self.set(CSR_OTP_GP_REG, 0x0030_0000);
            self.clear(CSR_OTP_GP_REG, 0x0002_0000);
        }
        let mut out = vec![0u8; 2048];
        let mut result = Ok(());
        for addr in (0..2048usize).step_by(2) {
            self.w(CSR_EEPROM_REG, ((addr as u32) << 1) & 0xFFFC);
            if !self.poll(CSR_EEPROM_REG, 1, 1, 5000) {
                result = Err(format!("reading its memory stopped at byte {}", addr));
                break;
            }
            let v = (self.r(CSR_EEPROM_REG) >> 16) as u16;
            if otp && self.r(CSR_OTP_GP_REG) & 0x0020_0000 != 0 {
                self.set(CSR_OTP_GP_REG, 0x0020_0000);
            }
            out[addr..addr + 2].copy_from_slice(&v.to_le_bytes());
        }
        self.clear(CSR_HW_IF_CONFIG_REG, EEPROM_OWN_SEM);
        result.map(|_| out)
    }

    fn parse_nvm(e: &[u8], device: u16) -> Nvm {
        let link = |word: usize| le16(e, 2 * word) as usize * 2;
        let calib = link(0x67);
        let regulatory = link(0x66);
        let radio_cfg = le16(e, 2 * 0x48);
        let mut mac = [0u8; 6];
        mac.copy_from_slice(&e[2 * 0x15..2 * 0x15 + 6]);
        let (mut tx_ant, mut rx_ant) = (((radio_cfg >> 8) & 0xF) as u8, ((radio_cfg >> 12) & 0xF) as u8);
        if tx_ant == 0 {
            tx_ant = 3;
        }
        if rx_ant == 0 {
            rx_ant = 3;
        }
        // (As Linux: the 6200's aerials are B and C, whatever its memory says.)
        if is_6200(device) {
            tx_ant = 6;
            rx_ant = 6;
        }
        let mut channels = Vec::new();
        let bands: [(usize, &[u8]); 4] = [
            (0x08, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]),
            (0x42, &[34, 36, 38, 40, 42, 44, 46, 48, 52, 56, 60, 64]),
            (0x5C, &[100, 104, 108, 112, 116, 120, 124, 128, 132, 136, 140]),
            (0x74, &[145, 149, 153, 157, 161, 165]),
        ];
        for (offset, list) in bands {
            for (k, &ch) in list.iter().enumerate() {
                let flags = e.get(offset + regulatory + 2 * k).copied().unwrap_or(0);
                // (Only the 20 MHz channels a station uses.)
                if flags & 1 != 0 && (ch <= 14 || ch % 4 == 0 || ch >= 149) {
                    channels.push((ch, flags));
                }
            }
        }
        Nvm { mac, tx_ant, rx_ant, radio_cfg, xtal: [le16(e, 2 * 0x128 + calib), le16(e, 2 * 0x129 + calib)], raw_temp: le16(e, 2 * 0x12B + calib), channels }
    }

    // ---- rings --------------------------------------------------------------------------------

    fn rx_init(&mut self) {
        self.rx_read = 0;
        for k in 0..RING {
            let a = self.rx_buf.phys() + (k * RB_SIZE) as u64;
            unsafe { self.rx_bd.ptr::<u32>().add(k).write_volatile((a >> 8) as u32) };
        }
        self.rb_stts.bytes_mut().fill(0);
        self.w(FH_MEM_RCSR_CHNL0_CONFIG_REG, 0);
        self.w(FH_MEM_RCSR_CHNL0_RBDCB_WPTR, 0);
        self.w(FH_MEM_RCSR_CHNL0_FLUSH_RB_REQ, 0);
        self.w(FH_RSCSR_CHNL0_RDPTR, 0);
        self.w(FH_RSCSR_CHNL0_WPTR, 0);
        self.w(FH_RSCSR_CHNL0_RBDCB_BASE_REG, (self.rx_bd.phys() >> 8) as u32);
        self.w(FH_RSCSR_CHNL0_STTS_WPTR_REG, (self.rb_stts.phys() >> 4) as u32);
        // On, 4 KB buffers, 256 of them, the host told when frames come (Solon looks itself).
        self.w(FH_MEM_RCSR_CHNL0_CONFIG_REG, 0x8000_0000 | 0x4 | 0x1000 | (0x11 << 4) | (8 << 20));
        self.w(FH_RSCSR_CHNL0_WPTR, ((RING - 1) & !7) as u32);
    }

    fn tx_init(&mut self) {
        self.prph_w(SCD_TXFACT, 0);
        self.w(FH_KW_MEM_ADDR_REG, (self.kw.phys() >> 4) as u32);
        for q in 0..ALL_QUEUES {
            // (The unused queues are never switched on; they share the command queue's ring.)
            let ring = &self.tfd[q.min(QUEUES - 1)];
            if q < QUEUES {
                zero(ring);
            }
            self.w(fh_cbbc(q), (ring.phys() >> 8) as u32);
        }
        self.wptr = [0; QUEUES];
        self.rptr = [0; QUEUES];
        zero(&self.bc);
    }

    /// After the firmware is alive: the scheduler set up, and the queues switched on.
    fn tx_start(&mut self) {
        self.scd_base = self.prph_r(SCD_SRAM_BASE_ADDR);
        let clear = (((0x7E0 + ALL_QUEUES * 2) & 0xFFFC) - 0x600) / 4;
        self.mem_w(self.scd_base + 0x600, &vec![0u32; clear]);
        self.prph_w(SCD_DRAM_BASE_ADDR, (self.bc.phys() >> 10) as u32);
        self.prph_w(SCD_CHAINEXT_EN, 0);
        self.queue_on(CMD_QUEUE, CMD_FIFO);
        self.prph_w(SCD_TXFACT, 0xFF);
        for ch in 0..8 {
            self.w(fh_tcsr_config(ch), 0x8000_0000 | 0x8);
        }
        self.w(FH_TX_CHICKEN_BITS_REG, self.r(FH_TX_CHICKEN_BITS_REG) | 0x2);
        self.prph_clear(APMG_PCIDEV_STT_REG, 0x800);
        for (q, fifo) in QUEUE_FIFOS.iter().enumerate() {
            self.queue_on(q, *fifo);
        }
    }

    fn queue_on(&mut self, q: usize, fifo: u32) {
        let qq = q as u32;
        self.prph_w(scd_queue_status(qq), 1 << 19);
        if q != CMD_QUEUE {
            self.prph_set(SCD_QUEUECHAIN_SEL, 1 << qq);
        }
        self.prph_clear(SCD_AGGR_SEL, 1 << qq);
        let ssn = self.rptr[q] as u32;
        self.wptr[q] = self.rptr[q];
        self.w(HBUS_TARG_WRPTR, (ssn & 0xFF) | qq << 8);
        self.prph_w(scd_queue_rdptr(qq), ssn);
        self.mem_w(self.scd_base + 0x600 + qq * 8, &[0, 64 | 64 << 16]);
        self.prph_w(scd_queue_status(qq), 1 << 3 | fifo | 1 << 4 | 0x017F_0000);
    }

    // ---- firmware -----------------------------------------------------------------------------

    fn load_section(&mut self, data: &[u8], dst: u32) -> Result<(), String> {
        for (k, piece) in data.chunks(0x20000).enumerate() {
            let at = dst + (k * 0x20000) as u32;
            self.chunk.bytes_mut()[..piece.len()].copy_from_slice(piece);
            let phys = self.chunk.phys();
            self.w(CSR_INT, INT_FH_TX);
            self.w(fh_tcsr_config(FH_SRVC_CHNL), 0);
            self.w(FH_SRVC_LOWER_BOUND + (FH_SRVC_CHNL - 9) * 4, at);
            self.w(FH_TFDIB_LOWER_BOUND + 8 * FH_SRVC_CHNL, phys as u32);
            self.w(FH_TFDIB_LOWER_BOUND + 8 * FH_SRVC_CHNL + 4, (((phys >> 32) as u32) << 28) | piece.len() as u32);
            self.w(fh_tcsr_buf_sts(FH_SRVC_CHNL), 1 << 20 | 1 << 12 | 3);
            self.w(fh_tcsr_config(FH_SRVC_CHNL), 0x8000_0000 | 0x0010_0000);
            if !self.poll(CSR_INT, INT_FH_TX, INT_FH_TX, 5_000_000) {
                return Err(format!("the firmware didn't go in (at {:#x}: INT {:#x}, TX status {:#x})", at, self.r(CSR_INT), self.r(FH_TSSR_TX_STATUS_REG)));
            }
            self.w(CSR_INT, INT_FH_TX);
            self.w(CSR_FH_INT_STATUS, 0x3);
        }
        Ok(())
    }

    /// Start the chip with one of the firmware's images, until it says it's alive.
    fn start_fw(&mut self, init: bool) -> Result<(), String> {
        if !self.prepare() {
            return Err(String::from("the chip didn't answer (it may belong to the management engine)"));
        }
        self.w(CSR_INT, 0xFFFF_FFFF);
        // The causes Linux enables (no interrupt reaches the processor, which Solon keeps
        // off at the PCI side and polls instead; the chip's status bits work as with them).
        self.w(CSR_INT_MASK, INT_SET_MASK);
        if self.r(CSR_GP_CNTRL) & HW_RF_KILL_SW == 0 {
            return Err(String::from("the wireless is switched off (the switch on the computer's side, or Fn and the key with the aerial on it)"));
        }
        self.w(CSR_UCODE_DRV_GP1_CLR, 0x2);
        self.w(CSR_UCODE_DRV_GP1_CLR, 0x4);
        self.w(CSR_INT, 0xFFFF_FFFF);
        if !self.apm_init() {
            return Err(String::from("the chip's clock didn't start"));
        }
        // Power from the main supply; the radio's kind as its memory says; a workaround
        // Linux applies; then the rings.
        self.prph_w(APMG_PS_CTRL_REG, self.prph_r(APMG_PS_CTRL_REG) & !0x0300_0000);
        let rc = self.nvm.radio_cfg as u32;
        let v = (self.r(CSR_HW_IF_CONFIG_REG) & !0xFC0F) | (self.hw_rev & 0xF) | (rc & 3) << 10 | ((rc >> 2) & 3) << 14 | ((rc >> 4) & 3) << 12;
        self.w(CSR_HW_IF_CONFIG_REG, v | MAC_SI | RADIO_SI);
        if is_6200(self.device) {
            self.w(CSR_GP_DRIVER_REG, 0x2);
        }
        self.prph_w(APMG_PS_CTRL_REG, self.prph_r(APMG_PS_CTRL_REG) | 0x0040_0000);
        self.rx_init();
        self.tx_init();
        let (inst, data) = if init { (self.fw.init.0.clone(), self.fw.init.1.clone()) } else { (self.fw.run.0.clone(), self.fw.run.1.clone()) };
        self.load_section(&inst, 0)?;
        self.load_section(&data, 0x0080_0000)?;
        self.w(CSR_RESET, 0);
        let end = now_us() + 1_000_000;
        while now_us() < end {
            self.pump();
            if self.alive.is_some() {
                return Ok(());
            }
            if self.dead {
                break;
            }
            crate::interrupts::sleep_ms(1);
        }
        Err(format!("the {} firmware didn't say it was alive (INT {:#x}, GP_CNTRL {:#x})", if init { "init" } else { "runtime" }, self.r(CSR_INT), self.r(CSR_GP_CNTRL)))
    }

    /// The steps after either image says it's alive (Linux's alive_notify).
    fn alive_notify(&mut self, init: bool) -> Result<(), String> {
        self.tx_start();
        // No WiMAX sharing the radio.
        self.cmd(COEX_PRIORITY_TABLE_CMD, &[0u8; 4 + 16 * 4], 500)?;
        let xtal = [IWL_PHY_CALIBRATE_CRYSTAL_FRQ_CMD, 0, 1, 1, self.nvm.xtal[0] as u8, self.nvm.xtal[1] as u8, 0, 0];
        self.keep_calib(&xtal);
        if !init {
            let results: Vec<Vec<u8>> = self.calib.iter().map(|c| c.1.clone()).collect();
            for r in results {
                self.cmd(REPLY_PHY_CALIBRATION_CMD, &r, 500)?;
            }
        } else {
            self.cmd(REPLY_PHY_CALIBRATION_CMD, &xtal, 500)?;
        }
        Ok(())
    }

    fn keep_calib(&mut self, c: &[u8]) {
        let op = c[0];
        match self.calib.iter_mut().find(|x| x.0 == op) {
            Some(x) => x.1 = c.to_vec(),
            None => self.calib.push((op, c.to_vec())),
        }
    }

    /// Take the chip over, measure its radio and start it. Ok when it's ready to tune.
    pub fn start(dev: &pci::Device, firmware: &[u8]) -> Result<Iwl, String> {
        let name = String::from(model(dev.vendor, dev.device).unwrap_or("Intel Wi-Fi"));
        let fw = parse_firmware(firmware)?;
        let (base, size) = dev.bar(0).ok_or("the chip has no registers")?;
        if base == 0 {
            return Err(String::from("the chip has no registers"));
        }
        dev.enable();
        // (As Linux: no retry timeout, which upsets the processor's deep sleep states.)
        dev.mask8(0x41, 0xFF, 0);
        let regs = crate::mmio::map_mmio(base, size.min(0x2000));
        let dma = |n: usize, a: usize| Dma::new(n, a);
        let mut c = Iwl {
            regs,
            name,
            device: dev.device,
            hw_rev: 0,
            nvm: Nvm { mac: [0; 6], tx_ant: 3, rx_ant: 3, radio_cfg: 0, xtal: [0; 2], raw_temp: 0, channels: Vec::new() },
            fw,
            calib: Vec::new(),
            calib_done: false,
            rx_bd: dma(RING * 4, 256),
            rx_buf: dma(RING * RB_SIZE, 4096),
            rb_stts: dma(16, 16),
            rx_read: 0,
            kw: dma(4096, 4096),
            bc: dma(ALL_QUEUES * 640, 1024),
            tfd: (0..QUEUES).map(|_| dma(RING * 128, 256)).collect(),
            cmd_buf: dma(RING * CMD_SLOT, 4096),
            hdr_buf: dma(RING * HDR_SLOT, 4096),
            body_buf: dma(RING * BODY_SLOT, 4096),
            chunk: dma(0x20000, 4096),
            wptr: [0; QUEUES],
            rptr: [0; QUEUES],
            scd_base: 0,
            replies: VecDeque::new(),
            frames: VecDeque::new(),
            rssi: -90,
            alive: None,
            channel: 0,
            joined: None,
            dead: false,
            tx_ok: 0,
            tx_failed: 0,
            rx_frames: 0,
        };
        let highest = [c.rx_buf.phys() + (RING * RB_SIZE) as u64, c.cmd_buf.phys() + (RING * CMD_SLOT) as u64, c.body_buf.phys() + (RING * BODY_SLOT) as u64].into_iter().max().unwrap_or(0);
        if highest >= 1 << 36 {
            return Err(format!("its memory is out of the chip's reach ({:#x})", highest));
        }
        c.hw_rev = c.r(CSR_HW_REV);
        kprintln!("wifi: {}: chip revision {:#x}, firmware {}.{}.{}.{}", c.name, c.hw_rev, c.fw.version >> 24, (c.fw.version >> 16) & 0xFF, (c.fw.version >> 8) & 0xFF, c.fw.version & 0xFF);
        if !c.prepare() {
            return Err(String::from("the chip didn't answer (it may belong to the management engine)"));
        }
        if !c.apm_init() {
            return Err(String::from("the chip's clock didn't start"));
        }
        let e = c.read_nvm()?;
        c.nvm = Self::parse_nvm(&e, dev.device);
        let m = c.nvm.mac;
        kprintln!("wifi: address {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, aerials {:#x}/{:#x}, radio {:#x}, {} channels: {:?}", m[0], m[1], m[2], m[3], m[4], m[5], c.nvm.tx_ant, c.nvm.rx_ant, c.nvm.radio_cfg, c.nvm.channels.len(), c.nvm.channels.iter().map(|x| x.0).collect::<Vec<_>>());
        if m == [0; 6] || m[0] & 1 != 0 {
            return Err(String::from("the chip has no address of its own"));
        }
        c.stop();
        // The init image: its calibrations.
        c.start_fw(true)?;
        kprintln!("wifi: init firmware alive");
        c.alive_notify(true)?;
        let all = 0x01 | 0x02 | 0x04 | 0x08 | 0x10 | 0x40u32;
        let mut cfg = vec![0u8; 92];
        cfg[0..4].copy_from_slice(&all.to_le_bytes());
        cfg[4..8].copy_from_slice(&all.to_le_bytes());
        cfg[8..12].copy_from_slice(&all.to_le_bytes());
        cfg[40..44].copy_from_slice(&1u32.to_le_bytes());
        c.cmd(CALIBRATION_CFG_CMD, &cfg, 500)?;
        if is_6205(c.device) {
            let temp = if c.nvm.raw_temp != 0 { c.nvm.raw_temp } else { 2700 };
            c.keep_calib(&[IWL_PHY_CALIBRATE_TEMP_OFFSET_CMD, 0, 1, 1, temp as u8, (temp >> 8) as u8, 0, 0]);
        }
        let end = now_us() + 2_000_000;
        while !c.calib_done && now_us() < end && !c.dead {
            c.pump();
            crate::interrupts::sleep_ms(1);
        }
        if !c.calib_done {
            return Err(String::from("the radio's calibration didn't finish"));
        }
        kprintln!("wifi: calibrated ({} results)", c.calib.len());
        c.stop();
        // The runtime image.
        c.start_fw(false)?;
        kprintln!("wifi: runtime firmware alive");
        c.alive_notify(false)?;
        let mut rt = vec![0u8; 92];
        // RX_BB, DC, LO, TX_IQ, RX_IQ, crystal, temperature, PAPD, transmit power; DC now.
        let rt_all = 0x01 | 0x02 | 0x04 | 0x08 | 0x10 | 0x40 | 0x80 | 0x100 | 0x400u32;
        rt[0..4].copy_from_slice(&rt_all.to_le_bytes());
        rt[4..8].copy_from_slice(&0x02u32.to_le_bytes());
        c.cmd(CALIBRATION_CFG_CMD, &rt, 500)?;
        c.cmd(TX_ANT_CONFIGURATION_CMD, &(c.nvm.tx_ant as u32).to_le_bytes(), 500)?;
        let first = c.nvm.channels.first().map_or(1, |x| x.0);
        c.rxon(first, None, 0, true)?;
        // Too hot: the radio stops at 114 °C and starts again at 95.
        c.w(CSR_UCODE_DRV_GP1_CLR, 0x8);
        let mut ct = [0u8; 12];
        ct[0..4].copy_from_slice(&95u32.to_le_bytes());
        ct[8..12].copy_from_slice(&114u32.to_le_bytes());
        c.cmd(REPLY_CT_KILL_CONFIG_CMD, &ct, 500)?;
        // Always awake.
        c.cmd(POWER_TABLE_CMD, &[0u8; 36], 500)?;
        kprintln!("wifi: {} is ready", c.name);
        Ok(c)
    }

    // ---- commands -----------------------------------------------------------------------------

    /// Send a command to the firmware and wait for its answer (up to `ms`).
    fn cmd(&mut self, id: u8, data: &[u8], ms: u64) -> Result<Vec<u8>, String> {
        if self.dead {
            return Err(String::from("the firmware has stopped"));
        }
        let q = CMD_QUEUE;
        let k = self.wptr[q];
        if (k + 1) % RING == self.rptr[q] {
            return Err(String::from("the command queue is full"));
        }
        let seq = (q as u16) << 8 | k as u16;
        let slot = unsafe { core::slice::from_raw_parts_mut(self.cmd_buf.ptr::<u8>().add(k * CMD_SLOT), CMD_SLOT) };
        let len = 4 + data.len().min(CMD_SLOT - 4);
        slot[0] = id;
        slot[1] = 0;
        slot[2..4].copy_from_slice(&seq.to_le_bytes());
        slot[4..len].copy_from_slice(&data[..len - 4]);
        let phys = self.cmd_buf.phys() + (k * CMD_SLOT) as u64;
        self.tfd_set(q, k, &[(phys, len)]);
        self.wptr[q] = (k + 1) % RING;
        self.w(HBUS_TARG_WRPTR, self.wptr[q] as u32 | (q as u32) << 8);
        let end = now_us() + ms * 1000;
        loop {
            self.pump();
            if let Some(i) = self.replies.iter().position(|r| r.1 == seq) {
                let r = self.replies.remove(i).unwrap();
                return Ok(r.2);
            }
            if self.dead || now_us() > end {
                return Err(format!("command {:#04x} wasn't answered{}", id, if self.dead { " (the firmware has stopped)" } else { "" }));
            }
            core::hint::spin_loop();
        }
    }

    fn tfd_set(&mut self, q: usize, k: usize, tbs: &[(u64, usize)]) {
        let t = unsafe { core::slice::from_raw_parts_mut(self.tfd[q].ptr::<u8>().add(k * 128), 128) };
        t.fill(0);
        t[3] = tbs.len() as u8;
        for (i, &(a, l)) in tbs.iter().enumerate() {
            let at = 4 + i * 6;
            t[at..at + 4].copy_from_slice(&(a as u32).to_le_bytes());
            t[at + 4..at + 6].copy_from_slice(&((((a >> 32) & 0xF) as u16) | (l as u16) << 4).to_le_bytes());
        }
    }

    /// The radio's settings: channel, the access point (if any; with the association ID once
    /// associated), and whether to hear every network (looking round).
    fn rxon(&mut self, channel: u8, bss: Option<&Bss>, aid: u16, all: bool) -> Result<(), String> {
        let mut r = [0u8; 50];
        r[0..6].copy_from_slice(&self.nvm.mac);
        if let Some(b) = bss {
            r[8..14].copy_from_slice(&b.bssid);
        }
        r[24] = 3; // a station in an infrastructure network
        let rx = self.nvm.rx_ant as u16;
        let n = (rx & 1) + (rx >> 1 & 1) + (rx >> 2 & 1);
        r[26..28].copy_from_slice(&(rx << 1 | n << 12 | n << 10).to_le_bytes());
        let five = channel > 14;
        r[28] = 0x15;
        r[29] = if five { 0 } else { 0x0F };
        r[30..32].copy_from_slice(&aid.to_le_bytes());
        let cap = bss.map_or(0, |b| b.capability);
        let mut flags = 1u32 << 15;
        if five {
            flags |= 1 << 4;
        } else {
            flags |= 1 | 1 << 2;
            if cap & 0x0400 != 0 {
                flags |= 1 << 4;
            }
        }
        if cap & 0x0020 != 0 {
            flags |= 1 << 5;
        }
        r[32..36].copy_from_slice(&flags.to_le_bytes());
        // Groups, beacons, no decrypting (Solon decrypts), and everything when looking round.
        let mut filter = 1u32 << 2 | 1 << 6 | 1 << 3 | 1 << 4;
        if all {
            filter |= 1;
        }
        if aid != 0 {
            filter |= 1 << 5;
        }
        r[36..40].copy_from_slice(&filter.to_le_bytes());
        r[40..42].copy_from_slice(&(channel as u16).to_le_bytes());
        r[42] = 0xFF;
        r[43] = 0xFF;
        r[44] = 0xFF;
        if aid != 0 {
            // Associated: the access point's beacon timing first.
            let b = bss.unwrap();
            let bi = b.beacon_interval.max(1) as u64;
            let mut t = [0u8; 20];
            t[0..8].copy_from_slice(&b.tsf.to_le_bytes());
            t[8..10].copy_from_slice(&(bi as u16).to_le_bytes());
            t[12..16].copy_from_slice(&((bi * 1024 - b.tsf % (bi * 1024)) as u32).to_le_bytes());
            t[16..18].copy_from_slice(&10u16.to_le_bytes());
            t[18] = b.dtim_period.max(1);
            self.cmd(REPLY_RXON_TIMING, &t, 500)?;
            // The usual contention settings (best effort, background, video, voice), as
            // Linux sends after timing; with no QoS flag set the firmware sends as a plain
            // station.
            let mut q = [0u8; 4 + 4 * 8];
            for (k, (cw_min, cw_max, aifs, txop)) in [(15u16, 1023u16, 3u8, 0u16), (15, 1023, 7, 0), (7, 15, 2, 94), (3, 7, 2, 47)].iter().enumerate() {
                let at = 4 + 8 * k;
                q[at..at + 2].copy_from_slice(&cw_min.to_le_bytes());
                q[at + 2..at + 4].copy_from_slice(&cw_max.to_le_bytes());
                q[at + 4] = *aifs;
                q[at + 6..at + 8].copy_from_slice(&txop.to_le_bytes());
            }
            self.cmd(REPLY_QOS_PARAM, &q, 500)?;
            self.cmd(REPLY_RXON, &r, 500)?;
        } else {
            self.cmd(REPLY_RXON, &r, 500)?;
            // The firmware forgets its stations at a full RXON: the broadcast one again, and the
            // access point's.
            self.add_station(BCAST_STA, [0xFF; 6], five)?;
            if let Some(b) = bss {
                self.add_station(AP_STA, b.bssid, five)?;
            }
        }
        self.channel = channel;
        // (And after every change of channel, how strong to send, or nothing is sent.)
        self.cmd(REPLY_TX_POWER_DBM_CMD, &[30, 0x40, 0x7F, 0], 500)?;
        Ok(())
    }

    fn add_station(&mut self, id: u8, addr: Mac, five: bool) -> Result<(), String> {
        let mut s = [0u8; 92];
        s[4..10].copy_from_slice(&addr);
        s[12] = id;
        let r = self.cmd(REPLY_ADD_STA, &s, 500)?;
        if r.first().is_some_and(|&st| st != 1) {
            return Err(format!("the radio didn't take station {} (status {})", id, r[0]));
        }
        // How fast to send to it, falling back as frames fail: 24 Mbit/s down to 6 (and on
        // 2.4 GHz on down to 1); just the lowest for the broadcast station.
        let first = self.first_ant();
        let ant = (first as u32) << 14;
        let rates: [u32; 16] = if id == BCAST_STA {
            [if five { 13 } else { 10 | 0x200 }; 16]
        } else if five {
            [9, 9, 7, 7, 5, 5, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13]
        } else {
            [9, 9, 7, 7, 5, 5, 13, 13, 110 | 0x200, 55 | 0x200, 20 | 0x200, 10 | 0x200, 10 | 0x200, 10 | 0x200, 10 | 0x200, 10 | 0x200]
        };
        let mut lq = [0u8; 88];
        lq[0] = id;
        lq[6] = first;
        let all = self.nvm.tx_ant;
        lq[7] = if all & !first == 0 { 3 } else if all.count_ones() == 2 { all } else { all & !first };
        lq[12..14].copy_from_slice(&4000u16.to_le_bytes());
        lq[14] = 3;
        for (k, r) in rates.iter().enumerate() {
            lq[20 + 4 * k..24 + 4 * k].copy_from_slice(&(r | ant).to_le_bytes());
        }
        self.cmd(REPLY_TX_LINK_QUALITY_CMD, &lq, 500)?;
        Ok(())
    }

    // ---- what the firmware sends ---------------------------------------------------------------

    /// Take in whatever the chip has put in the receive ring.
    fn pump(&mut self) {
        let int = self.r(CSR_INT);
        if int & (INT_SW_ERR | INT_HW_ERR) != 0 && !self.dead && int != 0xFFFF_FFFF {
            self.w(CSR_INT, INT_SW_ERR | INT_HW_ERR);
            self.dead = true;
            self.error_log(int);
        }
        let closed = (unsafe { core::ptr::read_volatile(self.rb_stts.ptr::<u16>()) } & 0x0FFF) as usize % RING;
        let mut any = false;
        while self.rx_read != closed {
            let k = self.rx_read;
            let buf = unsafe { core::slice::from_raw_parts(self.rx_buf.ptr::<u8>().add(k * RB_SIZE), RB_SIZE) }.to_vec();
            let mut off = 0;
            while off + 8 < RB_SIZE {
                let lnf = le32(&buf, off);
                if lnf == 0x5555_0000 {
                    break;
                }
                let len = (lnf & 0x3FFF) as usize;
                if len < 4 || off + 4 + len > RB_SIZE {
                    break;
                }
                let pkt = &buf[off + 4..off + 4 + len];
                self.packet(pkt[0], le16(pkt, 2), &pkt[4..]);
                off += (len + 4 + 63) & !63;
            }
            self.rx_read = (k + 1) % RING;
            any = true;
        }
        if any {
            self.w(FH_RSCSR_CHNL0_WPTR, ((self.rx_read + RING - 1) % RING & !7) as u32);
        }
    }

    fn packet(&mut self, cmd: u8, seq: u16, data: &[u8]) {
        match cmd {
            REPLY_ALIVE => {
                let valid = le32(data, 28);
                let ver = (data[1], data[0]);
                self.alive = (valid == 1).then(|| le32(data, 20));
                kprintln!("wifi: firmware {}.{} says it's alive ({}), type {}/{}", ver.0, ver.1, if valid == 1 { "all well" } else { "NOT valid" }, data.get(12).copied().unwrap_or(0), data.get(13).copied().unwrap_or(0));
                if valid != 1 {
                    self.dead = true;
                }
                return;
            }
            REPLY_ERROR => {
                kprintln!("wifi: the firmware refused command {:#04x} (error {:#x}, {:#x})", data.get(4).copied().unwrap_or(0), le32(data, 0), le32(data, 8));
            }
            CALIBRATION_RES_NOTIFICATION if !data.is_empty() => {
                let c = data.to_vec();
                self.keep_calib(&c);
                return;
            }
            CALIBRATION_COMPLETE_NOTIFICATION => {
                self.calib_done = true;
                return;
            }
            CARD_STATE_NOTIFICATION => {
                kprintln!("wifi: radio state {:#x} (1: switched off by its switch, 2: by software, 4: too hot)", le32(data, 0));
                return;
            }
            REPLY_RX_PHY_CMD if data.len() >= 52 => {
                // (After its counts, the time stamps, the flags and the channel.)
                let ncphy = &data[20..52];
                let agc = ((le32(ncphy, 4) & 0xFE00) >> 9) as i32;
                let ab = le32(ncphy, 8);
                let c = le32(ncphy, 12) & 0xFF;
                let max = (ab & 0xFF).max((ab >> 16) & 0xFF).max(c) as i32;
                self.rssi = (max - agc - 44).clamp(-100, 0) as i8;
                return;
            }
            REPLY_RX_MPDU_CMD if data.len() >= 4 => {
                let n = le16(data, 0) as usize;
                if data.len() < 4 + n + 4 {
                    return;
                }
                let status = le32(data, 4 + n);
                if status & 3 != 3 {
                    return;
                }
                let mut f = data[4..4 + n].to_vec();
                // (With the checksum at the end: off.)
                if f.len() > 28 && crc32(&f[..f.len() - 4]).to_le_bytes() == f[f.len() - 4..] {
                    f.truncate(f.len() - 4);
                }
                self.rx_frames += 1;
                if self.frames.len() < 512 {
                    self.frames.push_back((f, self.rssi));
                }
                return;
            }
            _ => {}
        }
        // Answers to what was sent: commands, and the frames sent (their status).
        if seq & 0x8000 == 0 {
            let q = ((seq >> 8) & 0x1F) as usize;
            let k = (seq & 0xFF) as usize;
            if q < QUEUES {
                self.rptr[q] = (k + 1) % RING;
            }
            if cmd == REPLY_TX && q == DATA_QUEUE {
                let st = le16(data, 32) & 0xFF;
                if st == 1 || st == 2 {
                    self.tx_ok += 1;
                } else {
                    self.tx_failed += 1;
                    if self.tx_failed <= 8 || self.tx_failed % 100 == 0 {
                        kprintln!("wifi: a frame wasn't delivered (status {:#x}, {} tries)", st, data.get(3).copied().unwrap_or(0));
                    }
                }
                return;
            }
            if q == CMD_QUEUE && self.replies.len() < 64 {
                self.replies.push_back((cmd, seq, data.to_vec()));
            }
        }
    }

    /// The firmware stopped: what it says went wrong, for the log.
    fn error_log(&mut self, int: u32) {
        let mut line = format!("wifi: the firmware stopped (INT {:#x})", int);
        if let Some(table) = self.alive.filter(|&t| t != 0) {
            let v = self.mem_r(table, 12);
            line += &format!(": error {:#x} at {:#x}, {:x?}", v.get(1).copied().unwrap_or(0), v.get(2).copied().unwrap_or(0), &v[3..]);
        }
        kprintln!("{}", line);
    }

    /// The first aerial it can send on (its rates name one).
    fn first_ant(&self) -> u8 {
        let m = self.nvm.tx_ant;
        if m == 0 { ANT_A } else { m & m.wrapping_neg() }
    }

    /// Where it stands, for the log.
    pub fn diag(&self) -> String {
        format!("channel {}, {} frames heard, {} sent and {} not delivered, firmware {}", self.channel, self.rx_frames, self.tx_ok, self.tx_failed, if self.dead { "stopped" } else { "running" })
    }

    pub fn stop_radio(&mut self) {
        self.stop();
        self.dead = true;
    }
}

const IWL_PHY_CALIBRATE_CRYSTAL_FRQ_CMD: u8 = 15;
const IWL_PHY_CALIBRATE_TEMP_OFFSET_CMD: u8 = 18;

impl Radio for Iwl {
    fn mac(&self) -> Mac {
        self.nvm.mac
    }

    fn channels(&self) -> Vec<(u8, bool)> {
        // Active scanning where its memory allows it and there's no radar to listen for.
        self.nvm.channels.iter().map(|&(ch, f)| (ch, f & 0x08 != 0 && f & 0x10 == 0)).collect()
    }

    fn tune(&mut self, channel: u8) -> bool {
        self.joined = None;
        match self.rxon(channel, None, 0, true) {
            Ok(()) => true,
            Err(e) => {
                kprintln!("wifi: tuning to channel {}: {}", channel, e);
                false
            }
        }
    }

    fn join(&mut self, bss: &Bss) -> bool {
        match self.rxon(bss.channel, Some(bss), 0, false) {
            Ok(()) => {
                self.joined = Some((bss.clone(), 0));
                true
            }
            Err(e) => {
                kprintln!("wifi: setting up for {}: {}", bss.name(), e);
                false
            }
        }
    }

    fn associated(&mut self, bss: &Bss, aid: u16) -> bool {
        // As Linux: the settings again without the association (the stations put back),
        // then with it.
        let r = self.rxon(bss.channel, Some(bss), 0, false).and_then(|_| self.rxon(bss.channel, Some(bss), aid, false));
        match r {
            Ok(()) => {
                self.joined = Some((bss.clone(), aid));
                true
            }
            Err(e) => {
                kprintln!("wifi: associating with {}: {}", bss.name(), e);
                false
            }
        }
    }

    fn leave(&mut self) {
        self.joined = None;
        let ch = self.channel;
        let _ = self.rxon(ch, None, 0, false);
    }

    fn send(&mut self, f: &[u8]) -> bool {
        if self.dead || f.len() < 24 || f.len() > BODY_SLOT + 32 {
            return false;
        }
        let q = DATA_QUEUE;
        let k = self.wptr[q];
        if (k + 1) % RING == self.rptr[q] {
            self.pump();
            if (k + 1) % RING == self.rptr[q] {
                return false;
            }
        }
        let hlen = crate::wifi::frame::header_len(f).min(f.len());
        let to = crate::wifi::frame::addr(f, 0);
        let group = to[0] & 1 != 0;
        let to_ap = self.joined.as_ref().is_some_and(|j| j.0.bssid == to);
        let associated = self.joined.as_ref().is_some_and(|j| j.1 != 0);
        let data = f[0] & 0x0C == 0x08;
        let five = self.channel > 14;
        let sta = if to_ap { AP_STA } else { BCAST_STA };
        let mut flags = 0u32;
        if !group {
            flags |= 1 << 3;
        }
        let mut rate = 0u32;
        if data && to_ap && associated {
            flags |= 1 << 4; // the station's rate table
        } else {
            rate = (self.first_ant() as u32) << 14 | if five { 13 } else { 10 | 0x200 };
        }
        // The command, the TX command, the 802.11 header (padded to four bytes).
        let pad = (4 + 56 + hlen) % 4 != 0;
        if pad {
            flags |= 1 << 20;
        }
        let head_len = (4 + 56 + hlen + 3) & !3;
        let seq = (q as u16) << 8 | k as u16;
        let hp = self.hdr_buf.phys() + (k * HDR_SLOT) as u64;
        let h = unsafe { core::slice::from_raw_parts_mut(self.hdr_buf.ptr::<u8>().add(k * HDR_SLOT), HDR_SLOT) };
        h.fill(0);
        h[0] = REPLY_TX;
        h[2..4].copy_from_slice(&seq.to_le_bytes());
        let t = &mut h[4..];
        t[0..2].copy_from_slice(&(f.len() as u16).to_le_bytes());
        t[4..8].copy_from_slice(&flags.to_le_bytes());
        t[12..16].copy_from_slice(&rate.to_le_bytes());
        t[16] = sta;
        t[40..44].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        let scratch = hp + 4 + 8;
        t[44..48].copy_from_slice(&(scratch as u32).to_le_bytes());
        t[48] = (scratch >> 32) as u8;
        t[49] = 60;
        t[50] = if data { 15 } else { 3 };
        t[51] = 8;
        if !data {
            let assoc_req = f[0] & 0xFC == 0x00;
            t[52..54].copy_from_slice(&(if assoc_req { 3u16 } else { 2 }).to_le_bytes());
        }
        t[56..56 + hlen].copy_from_slice(&f[..hlen]);
        let body = &f[hlen..];
        let bp = self.body_buf.phys() + (k * BODY_SLOT) as u64;
        unsafe { core::ptr::copy_nonoverlapping(body.as_ptr(), self.body_buf.ptr::<u8>().add(k * BODY_SLOT), body.len()) };
        // The scheduler's count of the bytes going out.
        let bc = ((f.len() + 8) as u16) | (sta as u16) << 12;
        let table = unsafe { core::slice::from_raw_parts_mut(self.bc.ptr::<u16>().add(q * 320), 320) };
        table[k] = bc;
        if k < 64 {
            table[256 + k] = bc;
        }
        let tbs: Vec<(u64, usize)> = if body.is_empty() { vec![(hp, head_len)] } else { vec![(hp, head_len), (bp, body.len())] };
        self.tfd_set(q, k, &tbs);
        self.wptr[q] = (k + 1) % RING;
        self.w(HBUS_TARG_WRPTR, self.wptr[q] as u32 | (q as u32) << 8);
        true
    }

    fn receive(&mut self, buf: &mut [u8]) -> Option<(usize, i8)> {
        if self.frames.is_empty() {
            self.pump();
        }
        let (f, rssi) = self.frames.pop_front()?;
        let n = f.len().min(buf.len());
        buf[..n].copy_from_slice(&f[..n]);
        Some((n, rssi))
    }
}
