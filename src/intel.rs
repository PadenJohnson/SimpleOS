//! Intel graphics (2011 onward): Solon's own driver, alongside the firmware's screen.
//!
//! What it does:
//! - Knows the chip: its generation from the PCI device ID (Sandy Bridge = gen 6 ... Raptor
//!   Lake = gen 12), and reads what the firmware set up: which pipes run, at what size, on
//!   which output (laptop panel on LVDS or eDP, HDMI, DisplayPort, VGA), from the transcoder
//!   and port registers, as Linux's i915 driver reads them. Settings and the log show it.
//! - Reads monitors' EDID (their names and best modes) over the chip's own I2C controller
//!   (GMBUS), on the pins each output uses.
//! - Brings the laptop's panel back after deep sleep. The firmware doesn't: everything in the
//!   display engine is reset. Before sleeping the driver keeps the registers that describe the
//!   panel's picture (power wells, clocks, PLLs, the port, the transcoder's timings, the pipe,
//!   the plane and its memory, the panel power and backlight); afterwards it writes them back
//!   in the order i915 enables things, waits where the hardware must lock or power up, and
//!   trains the link again (eDP: training patterns 1 and 2 with the panel told over AUX;
//!   Sandy and Ivy Bridge: the FDI link to the chipset). It then checks that the pipe really
//!   runs (its frame counter moves). Skylake to Comet Lake with an eDP panel on port A, and
//!   Sandy and Ivy Bridge with an LVDS or eDP panel, have this path; others don't yet, so
//!   they sleep lightly.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use spin::Mutex;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Gen {
    /// Sandy Bridge (6), Ivy Bridge (7): pipes feed the chipset (PCH) over FDI.
    Snb,
    Ivb,
    /// Haswell (7.5), Broadwell (8): DDI ports.
    Hsw,
    Bdw,
    /// Skylake, Kaby Lake, Coffee/Whiskey/Comet/Amber Lake (9).
    Skl,
    /// Ice Lake and later (11, 12).
    Icl,
    Tgl,
}

impl Gen {
    fn name(self) -> &'static str {
        match self {
            Gen::Snb => "Sandy Bridge",
            Gen::Ivb => "Ivy Bridge",
            Gen::Hsw => "Haswell",
            Gen::Bdw => "Broadwell",
            Gen::Skl => "Skylake to Comet Lake",
            Gen::Icl => "Ice Lake",
            Gen::Tgl => "Tiger Lake or later",
        }
    }
    fn ddi(self) -> bool {
        !matches!(self, Gen::Snb | Gen::Ivb)
    }
    /// The graphics translation table has 8-byte entries (Broadwell on; before, 4-byte).
    fn gtt64(self) -> bool {
        !matches!(self, Gen::Snb | Gen::Ivb | Gen::Hsw)
    }
    /// Solon can light a second monitor on this generation.
    fn lights_second(self) -> bool {
        matches!(self, Gen::Snb | Gen::Ivb | Gen::Hsw | Gen::Bdw | Gen::Skl)
    }
}

/// The generation from the PCI device ID (display-capable chips only; the Atom kinds, whose
/// display engines differ, aren't driven).
pub fn generation(id: u16) -> Option<Gen> {
    Some(match id {
        0x0102 | 0x0106 | 0x010A | 0x0112 | 0x0116 | 0x0122 | 0x0126 => Gen::Snb,
        0x0152 | 0x0156 | 0x015A | 0x0162 | 0x0166 | 0x016A => Gen::Ivb,
        0x0400..=0x0D2F if matches!(id >> 8, 0x04 | 0x0A | 0x0C | 0x0D) => Gen::Hsw,
        0x1600..=0x16FF => Gen::Bdw,
        0x1900..=0x19FF | 0x5900..=0x59FF | 0x3E00..=0x3EFF | 0x9B00..=0x9BFF | 0x87C0..=0x87CF => Gen::Skl,
        0x8A00..=0x8AFF | 0x4E00..=0x4EFF => Gen::Icl,
        0x9A00..=0x9AFF | 0x4C00..=0x4CFF | 0x4600..=0x46FF | 0xA700..=0xA7FF => Gen::Tgl,
        _ => return None,
    })
}

#[derive(Clone, Debug, Default)]
pub struct Output {
    /// "laptop panel (eDP)", "HDMI", "DisplayPort", "VGA", "LVDS panel".
    pub kind: String,
    /// Port letter (A = the panel's on most laptops).
    pub port: char,
    pub pipe: char,
    pub width: u32,
    pub height: u32,
    pub monitor: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub chip: String,
    pub outputs: Vec<Output>,
    pub restorable: bool,
}

struct Gpu {
    mmio: u64,
    gen: Gen,
    device: u16,
    /// The panel: which transcoder (eDP's own, or A/B/C), pipe and port.
    panel: Option<Panel>,
    saved: Vec<(u32, u32)>,
    /// BAR 0 (registers, then the graphics translation table in its upper half) and BAR 2
    /// (the aperture: memory as the GPU's addresses map it), physical address and size.
    bar0: (u64, u64),
    aperture: Option<(u64, u64)>,
}

#[derive(Clone, Copy, Debug)]
struct Panel {
    edp: bool,
    pipe: u32,
    /// Transcoder register offset (eDP's at 0x6F000-ish, else pipe * 0x1000).
    trans: u32,
    port: u32,
    lanes: u32,
}

static GPU: Mutex<Option<Gpu>> = Mutex::new(None);
pub static REPORT: Mutex<Option<Report>> = Mutex::new(None);

fn r(g: &Gpu, off: u32) -> u32 {
    unsafe { read_volatile((g.mmio + off as u64) as *const u32) }
}
fn w(g: &Gpu, off: u32, v: u32) {
    unsafe { write_volatile((g.mmio + off as u64) as *mut u32, v) }
}

fn wait_us(us: u64) {
    let end = crate::cpu::now_us() + us;
    while crate::cpu::now_us() < end {
        core::hint::spin_loop();
    }
}

/// Wait until (reg & mask) == want, up to `ms`.
fn wait_for(g: &Gpu, off: u32, mask: u32, want: u32, ms: u64) -> bool {
    let end = crate::cpu::now_us() + ms * 1000;
    loop {
        if r(g, off) & mask == want {
            return true;
        }
        if crate::cpu::now_us() > end {
            return false;
        }
        core::hint::spin_loop();
    }
}

// ---- reading what the firmware set up --------------------------------------------------------

/// Pixel size and refresh from a transcoder's timing registers (at `base`, HTOTAL first).
fn timings(g: &Gpu, base: u32, clock_khz: u32) -> (u32, u32, u32) {
    let h = r(g, base);
    let v = r(g, base + 0x0C);
    let (hact, htot) = ((h & 0xFFFF) + 1, (h >> 16) + 1);
    let (vact, vtot) = ((v & 0xFFFF) + 1, (v >> 16) + 1);
    let hz = if clock_khz > 0 && htot > 0 && vtot > 0 { (clock_khz as u64 * 1000 / (htot as u64 * vtot as u64)) as u32 } else { 0 };
    (hact & 0x1FFF, vact & 0x1FFF, hz)
}

fn read_state(g: &mut Gpu) -> Vec<Output> {
    let mut outs = Vec::new();
    if g.gen.ddi() {
        // Transcoders A, B, C and eDP: which DDI port each drives, in what mode.
        for (name, func, tbase) in [('A', 0x60400u32, 0x60000u32), ('B', 0x61400, 0x61000), ('C', 0x62400, 0x62000), ('E', 0x6F400, 0x6F000)] {
            let f = r(g, func);
            if f & (1 << 31) == 0 {
                continue;
            }
            let port = if g.gen == Gen::Tgl { (f >> 27) & 0xF } else { (f >> 28) & 7 };
            let mode = (f >> 24) & 7;
            let edp = name == 'E' || (port == 0 && mode == 2);
            let pipe = if name == 'E' {
                match (f >> 12) & 7 {
                    0 | 4 => 0,
                    5 => 1,
                    6 => 2,
                    _ => 0,
                }
            } else {
                name as u32 - 'A' as u32
            };
            let kind = match mode {
                0 => "HDMI",
                1 => "DVI",
                2 if edp => "laptop panel (eDP)",
                2 | 3 => "DisplayPort",
                _ => "FDI",
            };
            let (w_, h_, _) = timings(g, tbase, 0);
            outs.push(Output { kind: String::from(kind), port: (b'A' + port as u8) as char, pipe: (b'A' + pipe as u8) as char, width: w_, height: h_, monitor: None });
            if edp && g.panel.is_none() {
                let lanes = match (r(g, 0x64000 + port * 0x100) >> 1) & 7 {
                    0 => 1,
                    1 => 2,
                    _ => 4,
                };
                g.panel = Some(Panel { edp: true, pipe, trans: tbase, port, lanes });
            }
        }
    } else {
        // Sandy and Ivy Bridge: CPU pipes, and the chipset's ports.
        for pipe in 0..3u32 {
            if r(g, 0x70008 + pipe * 0x1000) & (1 << 31) == 0 {
                continue;
            }
            let (w_, h_, _) = timings(g, 0x60000 + pipe * 0x1000, 0);
            let mut kind = String::from("display");
            let mut port = '?';
            let lvds = r(g, 0xE1180);
            let dpa = r(g, 0x64000);
            if lvds & (1 << 31) != 0 && ((lvds >> 29) & 3 == pipe || (g.gen == Gen::Snb && (lvds >> 30) & 1 == pipe)) {
                kind = String::from("laptop panel (LVDS)");
                port = 'L';
                g.panel.get_or_insert(Panel { edp: false, pipe, trans: 0xE0000 + pipe * 0x1000, port: 0, lanes: 0 });
            } else if dpa & (1 << 31) != 0 && (dpa >> 29) & 3 == pipe {
                kind = String::from("laptop panel (eDP)");
                port = 'A';
                g.panel.get_or_insert(Panel { edp: true, pipe, trans: 0x60000 + pipe * 0x1000, port: 0, lanes: ((dpa >> 19) & 7) + 1 });
            } else {
                for (p, reg, k) in [('B', 0xE4100u32, "DisplayPort"), ('C', 0xE4200, "DisplayPort"), ('D', 0xE4300, "DisplayPort"), ('B', 0xE1140, "HDMI"), ('C', 0xE1150, "HDMI"), ('D', 0xE1160, "HDMI"), ('V', 0xE1100, "VGA")] {
                    if r(g, reg) & (1 << 31) != 0 {
                        kind = String::from(k);
                        port = p;
                        break;
                    }
                }
            }
            outs.push(Output { kind, port, pipe: (b'A' + pipe as u8) as char, width: w_, height: h_, monitor: None });
        }
    }
    outs
}

// ---- EDID over GMBUS ----------------------------------------------------------------------------

/// GMBUS pins for an output (Sandy Bridge to Comet Lake): 2 VGA, 3 LVDS panel, 4 port C,
/// 5 port B, 6 port D. Ice Lake and later number them by port.
fn gmbus_pin(g: &Gpu, o: &Output) -> Option<u32> {
    if matches!(g.gen, Gen::Icl | Gen::Tgl) {
        return match o.port {
            'A' => Some(1),
            'B' => Some(2),
            'C' => Some(3),
            _ => None,
        };
    }
    match (o.kind.as_str(), o.port) {
        ("VGA", _) => Some(2),
        ("laptop panel (LVDS)", _) => Some(3),
        (_, 'B') => Some(5),
        (_, 'C') => Some(4),
        (_, 'D') => Some(6),
        _ => None,
    }
}

/// Wait for GMBUS to be ready for the next 4 bytes (HW_RDY); false on a NAK (nothing at that
/// address: no monitor) or after `ms`.
fn gmbus_ready(g: &Gpu, ms: u64) -> bool {
    let end = crate::cpu::now_us() + ms * 1000;
    loop {
        let s = r(g, 0xC5108);
        if s & (1 << 10) != 0 {
            return false;
        }
        if s & (1 << 11) != 0 {
            return true;
        }
        if crate::cpu::now_us() > end {
            return false;
        }
        core::hint::spin_loop();
    }
}

/// A monitor's EDID from address 0x50 on a GMBUS pin: its first block, and the first
/// extension (where HDMI monitors say what sound they take) if it has one.
fn gmbus_edid(g: &Gpu, pin: u32) -> Option<Vec<u8>> {
    let mut e = gmbus_block(g, pin, 0)?;
    if e[0..8] != [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0] {
        return None;
    }
    if e[126] > 0 {
        if let Some(x) = gmbus_block(g, pin, 128) {
            e.extend_from_slice(&x);
        }
    }
    Some(e)
}

/// 128 bytes from offset `at` at address 0x50 on a GMBUS pin.
fn gmbus_block(g: &Gpu, pin: u32, at: u8) -> Option<Vec<u8>> {
    let base = 0xC5100u32; // PCH GMBUS (all these generations)
    let (g0, g1, g2, g3) = (base, base + 4, base + 8, base + 0xC);
    w(g, g0, pin); // 100 kHz, this pin
    // Write the offset, then read 128 bytes; SW_RDY each step, as the manual says.
    w(g, g1, 1 << 31); // clear (SW_CLR_INT)
    w(g, g1, 0);
    w(g, g3, at as u32);
    w(g, g1, 1 << 30 | 1 << 25 | 1 << 16 | 0x50 << 1); // SW_RDY, cycle WAIT, 1 byte, write
    if !gmbus_ready(g, 20) {
        w(g, g1, 1 << 31);
        w(g, g1, 0);
        w(g, g0, 0);
        return None; // no answer (no monitor here)
    }
    w(g, g1, 1 << 30 | 1 << 27 | 1 << 25 | 128 << 16 | 0x50 << 1 | 1); // SW_RDY, STOP, WAIT, 128, read
    let mut out = Vec::with_capacity(128);
    while out.len() < 128 {
        if !gmbus_ready(g, 20) {
            break;
        }
        let v = r(g, g3);
        for k in 0..4 {
            if out.len() < 128 {
                out.push((v >> (8 * k)) as u8);
            }
        }
    }
    wait_for(g, g2, 1 << 9, 0, 10); // not active
    w(g, g1, 1 << 31);
    w(g, g1, 0);
    w(g, g0, 0);
    (out.len() == 128).then_some(out)
}

/// A monitor's name from its EDID (the 0xFC descriptor).
fn edid_name(e: &[u8]) -> Option<String> {
    (0..4).map(|k| &e[54 + k * 18..72 + k * 18]).find(|d| d[0] == 0 && d[1] == 0 && d[3] == 0xFC).map(|d| String::from(String::from_utf8_lossy(&d[5..18]).trim_end_matches(['\n', ' ']).trim()))
}

// ---- starting up --------------------------------------------------------------------------------

pub fn init(devices: &[crate::pci::Device]) {
    let Some(d) = devices.iter().find(|d| d.vendor == 0x8086 && d.class == 0x03 && d.bus == 0 && d.dev == 2) else { return };
    let Some(gen) = generation(d.device) else {
        kprintln!("intel: graphics {:04x} isn't one Solon drives (yet)", d.device);
        return;
    };
    let Some((bar, size)) = d.bar(0) else { return };
    if bar == 0 || size < 0x10_0000 {
        return;
    }
    d.enable();
    let mmio = crate::memory::map_mmio(bar, size.min(0x20_0000));
    let aperture = d.bar(2).filter(|a| a.0 != 0);
    let mut g = Gpu { mmio, gen, device: d.device, panel: None, saved: Vec::new(), bar0: (bar, size), aperture };
    let mut outs = read_state(&mut g);
    for o in outs.iter_mut() {
        if let Some(pin) = gmbus_pin(&g, o) {
            if let Some(e) = gmbus_edid(&g, pin) {
                o.monitor = edid_name(&e).or(Some(String::from("monitor")));
            }
        }
    }
    let restorable = restore_supported(&g);
    let chip = format!("Intel {:04x} ({})", d.device, gen.name());
    for o in &outs {
        kprintln!("intel: pipe {} on {} (port {}): {}x{}{}", o.pipe, o.kind, o.port, o.width, o.height, o.monitor.as_ref().map(|m| format!(", \"{}\"", m)).unwrap_or_default());
    }
    kprintln!("intel: {}; panel {:?}; brings the panel back after deep sleep: {}", chip, g.panel, if restorable { "yes" } else { "not on this kind yet" });
    *REPORT.lock() = Some(Report { chip, outputs: outs, restorable });
    // Monitors on outputs the firmware left dark (Sandy and Ivy Bridge: lit by `light_second`).
    if gen.lights_second() {
        hotplug_on(&g);
        let found = find_monitors(&g, true);
        *FOUND.lock() = found;
    }
    *GPU.lock() = Some(g);
}

fn restore_supported(g: &Gpu) -> bool {
    match (g.gen, g.panel) {
        (Gen::Skl, Some(p)) => p.edp && p.port == 0 && p.trans == 0x6F000,
        (Gen::Snb | Gen::Ivb, Some(_)) => true,
        _ => false,
    }
}

/// Solon can light this computer's panel again after deep sleep.
pub fn can_restore() -> bool {
    GPU.lock().as_ref().is_some_and(restore_supported)
}

// ---- deep sleep ---------------------------------------------------------------------------------

/// The registers that make up the panel's picture, in the order they're written back.
fn panel_registers(g: &Gpu) -> Vec<u32> {
    let Some(p) = g.panel else { return Vec::new() };
    let pipe = p.pipe * 0x1000;
    let mut v = Vec::new();
    match g.gen {
        Gen::Skl => {
            v.extend([0x46408, 0x45404, 0x45400]); // reset handshake; power wells (BIOS and driver requests)
            v.extend([0x6C058, 0x6C05C, 0x46000, 0x46010]); // DPLL_CTRL1/2, CDCLK_CTL, LCPLL1 (DPLL0)
            v.extend([0x45008]); // DBUF_CTL
            v.extend([0xC7208, 0xC720C, 0xC7210, 0xC7204]); // panel power: on/off delays, divisor, control
            v.extend((0..20).map(|k| 0x64E00 + k * 4)); // port A's voltage swing tables
            v.extend([0x64000, 0x64040]); // DDI_BUF_CTL A, DP_TP_CTL A
            let t = p.trans;
            v.extend([t, t + 4, t + 8, t + 0xC, t + 0x10, t + 0x14, t + 0x30, t + 0x34, t + 0x40, t + 0x44]); // timings, data/link M/N
            v.extend([0x6001C + pipe, t + 0x400, t + 0x410, 0x68180 + p.pipe * 0x800, 0x68170 + p.pipe * 0x800, 0x68174 + p.pipe * 0x800]); // PIPESRC, TRANS_DDI_FUNC_CTL, pipe scaler
            v.extend([0x70240 + pipe, 0x70244 + pipe, 0x70248 + pipe, 0x7024C + pipe, 0x70250 + pipe, 0x70254 + pipe, 0x70258 + pipe, 0x7025C + pipe, 0x70268 + pipe, 0x7027C + pipe]); // plane 1 watermarks, DDB
            v.extend([0x70188 + pipe, 0x7018C + pipe, 0x70190 + pipe, 0x701A4 + pipe, 0x70180 + pipe]); // plane stride, pos, size, offset, ctl
            v.extend([0xC8254, 0xC8250, 0x7019C + pipe]); // backlight; the plane's surface last (arms it)
        }
        Gen::Snb | Gen::Ivb => {
            v.extend([0xC6040, 0xC6044, 0xC6048, 0xC604C, 0xC7000, 0xC6014, 0xC6018]); // PCH FP0/1 A/B, DPLL_SEL, DPLL A/B
            v.extend([0x60100 + pipe, 0xF000C + pipe]); // FDI TX, RX control
            let cpu = 0x60000 + pipe;
            v.extend([cpu, cpu + 4, cpu + 8, cpu + 0xC, cpu + 0x10, cpu + 0x14, cpu + 0x30, cpu + 0x34, cpu + 0x40, cpu + 0x44, 0x6001C + pipe]); // CPU pipe timings, M/N, PIPESRC
            v.extend([0x68080 + p.pipe * 0x800, 0x68070 + p.pipe * 0x800, 0x68074 + p.pipe * 0x800]); // panel fitter
            let t = 0xE0000 + pipe;
            v.extend([t, t + 4, t + 8, t + 0xC, t + 0x10, t + 0x14]); // PCH transcoder timings
            v.extend([0xC7208, 0xC720C, 0xC7210, 0x45100 + p.pipe * 4, 0x45108, 0x4510C, 0x45110]); // panel delays; watermarks
            v.extend([0x70188 + pipe, 0x70184 + pipe, 0x70190 + pipe, 0x701A4 + pipe, 0x70180 + pipe]);
            v.extend([0xE1180, 0x64000, 0xC8254, 0xC8250, 0x48254, 0x48250]); // LVDS / eDP port; backlight
        }
        _ => {}
    }
    v
}

/// Before deep sleep: keep the panel's registers.
pub fn before_sleep() {
    let mut gl = GPU.lock();
    let Some(g) = gl.as_mut() else { return };
    let regs = panel_registers(g);
    g.saved = regs.iter().map(|&a| (a, r(g, a))).collect();
    let p = g.panel;
    // The pipe's and transcoder's enables and the plane surface, read separately below.
    if let Some(p) = p {
        let pipe = p.pipe * 0x1000;
        let extra = [0x70008 + pipe, 0x7F008, 0xF0008 + pipe, 0x7019C + pipe];
        for a in extra {
            let val = r(g, a);
            g.saved.push((a, val));
        }
    }
}

fn saved(g: &Gpu, a: u32) -> u32 {
    g.saved.iter().find(|s| s.0 == a).map(|s| s.1).unwrap_or(0)
}

fn put(g: &Gpu, a: u32) {
    w(g, a, saved(g, a));
}

/// After deep sleep: light the panel again. False if it didn't work (the caller then
/// restarts: the screen would stay dark).
pub fn after_sleep() -> bool {
    let gl = GPU.lock();
    let Some(g) = gl.as_ref() else { return true };
    cursor_after_sleep(g);
    overlay_after_sleep(g);
    let Some(p) = g.panel else { return true };
    if g.saved.is_empty() || !restore_supported(g) {
        return true;
    }
    let t0 = crate::cpu::now_us();
    // Coming back from hibernation is a start from power-off: the firmware has lit the panel
    // already, as it had when Solon first started. Then nothing is brought back: the steps
    // below are for a chip that was reset, and done to a picture that's showing they take it
    // apart (on a Latitude E6530 the screen flashed and stayed dark). Only the brightness is
    // put back as it was.
    let pipe = p.pipe * 0x1000;
    let lit = r(g, 0x70008 + pipe) & 1 << 30 != 0 && r(g, 0x70180 + pipe) & 1 << 31 != 0 && r(g, 0xC7200) & 1 << 31 != 0;
    let ok = if lit {
        for a in [0xC8254, 0xC8250, 0x48254, 0x48250] {
            if g.saved.iter().any(|s| s.0 == a) {
                put(g, a);
            }
        }
        kprintln!("intel: the panel was lit already (a start from power-off): left as the firmware lit it, brightness put back");
        true
    } else {
        match g.gen {
            Gen::Skl => restore_skl(g, p),
            Gen::Snb | Gen::Ivb => restore_ivb(g, p),
            _ => true,
        }
    };
    // Running? The pipe's frame counter must move.
    let fc = 0x70040 + p.pipe * 0x1000;
    let before = r(g, fc);
    wait_us(60_000);
    let running = r(g, fc) != before;
    kprintln!("intel: panel {} after deep sleep ({} ms; frame counter {} -> {})", if ok && running { "back" } else { "NOT back" }, (crate::cpu::now_us() - t0) / 1000, before, r(g, fc));
    // The second monitor, if one was lit.
    if ok && running {
        if let Some(lit) = LIT.lock().as_ref() {
            relight(g, lit);
        }
    }
    ok && running
}

/// Skylake to Comet Lake, eDP on port A through the eDP transcoder and pipe A (i915's
/// skl_display_core_init, then a modeset of that one pipe).
fn restore_skl(g: &Gpu, p: Panel) -> bool {
    let pipe = p.pipe * 0x1000;
    // The chipset reset handshake, power well 1 and misc I/O, then the others as before.
    w(g, 0x46408, r(g, 0x46408) | 1 << 4);
    w(g, 0x45404, r(g, 0x45404) | 1 << 29 | 1 << 3);
    if !wait_for(g, 0x45404, 1 << 28 | 1 << 2, 1 << 28 | 1 << 2, 20) {
        kprintln!("intel: power well 1 didn't come on");
        return false;
    }
    // Every well the firmware (its own request register) or a driver had on, and port A's I/O
    // well, now requested by the driver; then wait for each.
    let req = (saved(g, 0x45400) | saved(g, 0x45404)) & 0xAAAA_AAAA | 1 << 29 | 1 << 5 | 1 << 3;
    w(g, 0x45404, r(g, 0x45404) | req);
    if !wait_for(g, 0x45404, req >> 1, req >> 1, 50) {
        kprintln!("intel: power wells {:#x} of {:#x} on", r(g, 0x45404) & (req >> 1), req >> 1);
    }
    // CDCLK: DPLL0's rate, CDCLK's divider, then DPLL0 on.
    put(g, 0x6C058);
    put(g, 0x46000);
    w(g, 0x46010, saved(g, 0x46010) | 1 << 31);
    if !wait_for(g, 0x46010, 1 << 30, 1 << 30, 5) {
        kprintln!("intel: DPLL0 didn't lock");
        return false;
    }
    put(g, 0x6C05C);
    w(g, 0x45008, r(g, 0x45008) | 1 << 31);
    wait_for(g, 0x45008, 1 << 30, 1 << 30, 10);
    // Panel power on (its own delays first), then wait for it.
    for a in [0xC7208, 0xC720C, 0xC7210] {
        put(g, a);
    }
    w(g, 0xC7204, (saved(g, 0xC7204) | 1) & !(1 << 2));
    wait_for(g, 0xC7200, 1 << 31, 1 << 31, 600);
    // The link: the panel told the rate and lanes over AUX, then patterns 1 and 2.
    let ok = edp_train(g, p);
    // Transcoder timings, pipe source, the eDP transcoder's function, the pipe on.
    let t = p.trans;
    for a in [t, t + 4, t + 8, t + 0xC, t + 0x10, t + 0x14, t + 0x30, t + 0x34, t + 0x40, t + 0x44, 0x6001C + pipe] {
        put(g, a);
    }
    put(g, 0x68170 + p.pipe * 0x800);
    put(g, 0x68174 + p.pipe * 0x800);
    put(g, 0x68180 + p.pipe * 0x800);
    put(g, t + 0x410);
    w(g, t + 0x400, saved(g, t + 0x400) | 1 << 31);
    w(g, 0x7F008, saved(g, 0x7F008) | 1 << 31);
    wait_for(g, 0x7F008, 1 << 30, 1 << 30, 50);
    // The plane: its memory (DDB) and watermarks, layout, then the surface.
    for a in [0x7027C, 0x70240, 0x70244, 0x70248, 0x7024C, 0x70250, 0x70254, 0x70258, 0x7025C, 0x70268, 0x70188, 0x7018C, 0x70190, 0x701A4, 0x70180, 0x7019C] {
        put(g, a + pipe);
    }
    // Backlight, then the panel's backlight enable.
    put(g, 0xC8254);
    put(g, 0xC8250);
    w(g, 0xC7204, saved(g, 0xC7204) | 1);
    ok
}

/// An eDP native AUX write (port A's AUX channel): `data` at DPCD `addr`.
fn aux_write(g: &Gpu, addr: u32, data: &[u8]) -> bool {
    let ctl = 0x64010u32;
    let mut msg = Vec::with_capacity(4 + data.len());
    msg.push(0x80 | ((addr >> 16) & 0xF) as u8); // native write
    msg.push((addr >> 8) as u8);
    msg.push(addr as u8);
    msg.push((data.len() - 1) as u8);
    msg.extend_from_slice(data);
    for (k, chunk) in msg.chunks(4).enumerate() {
        let mut v = 0u32;
        for (j, b) in chunk.iter().enumerate() {
            v |= (*b as u32) << (24 - 8 * j);
        }
        w(g, ctl + 4 + k as u32 * 4, v);
    }
    // Send: busy, clear done and errors, 1600 us timeout, message size, sync pulses.
    let v = 1 << 31 | 1 << 30 | 1 << 28 | 1 << 25 | 3 << 26 | (msg.len() as u32) << 20 | 31 << 5 | 31;
    w(g, ctl, v);
    if !wait_for(g, ctl, 1 << 31, 0, 10) {
        return false;
    }
    let st = r(g, ctl);
    let reply = r(g, ctl + 4) >> 24;
    st & (1 << 28 | 1 << 25) == 0 && reply & 0x30 == 0 // no timeout or error, AUX ACK
}

/// eDP link training with the settings the firmware used (rate in DPLL_CTRL1, lanes and
/// voltage swing in DDI_BUF_CTL): the panel is told over AUX, then training patterns 1 and 2
/// for the time the panel needs, then normal pixels.
fn edp_train(g: &Gpu, p: Panel) -> bool {
    let buf = 0x64000u32;
    let tp = 0x64040u32;
    for k in 0..20 {
        put(g, 0x64E00 + k * 4);
    }
    let tp_base = (saved(g, tp) & !(7 << 8)) | 1 << 31;
    // The panel: power state D0, link rate and lane count as before.
    let rate = match (saved(g, 0x6C058) >> 1) & 7 {
        0 => 0x14, // 5.4 GHz (DPLL0 2700 MHz)
        1 => 0x0A, // 2.7
        2 => 0x06, // 1.62
        3 => 0x0C, // 3.24
        4 => 0x08, // 2.16
        5 => 0x10, // 4.32
        _ => 0x0A,
    };
    let told = aux_write(g, 0x600, &[1]) && aux_write(g, 0x100, &[rate, 0x80 | p.lanes as u8]);
    // The port on with its old lanes and swing, pattern 1.
    w(g, tp, tp_base); // enable, pattern 1
    w(g, buf, saved(g, buf) | 1 << 31);
    wait_us(600);
    aux_write(g, 0x102, &[0x21]); // panel: pattern 1, scrambling off
    wait_us(600);
    w(g, tp, tp_base | 1 << 8); // pattern 2
    aux_write(g, 0x102, &[0x22]);
    wait_us(800);
    w(g, tp, tp_base | 2 << 8); // idle
    wait_us(100);
    w(g, tp, tp_base | 3 << 8); // normal
    aux_write(g, 0x102, &[0x00]);
    let idle = r(g, buf) & (1 << 7) != 0;
    if !told {
        kprintln!("intel: the panel didn't answer over AUX (trained without it)");
    }
    !idle
}

/// Sandy and Ivy Bridge, in i915's order (ironlake_crtc_enable): the chipset's DPLL, the FDI
/// PLLs, the CPU pipe running, then the FDI link trained by hand (ivb_manual_fdi_link_train /
/// gen6), the chipset transcoder, the LVDS or eDP port, panel power, the plane, the backlight.
fn restore_ivb(g: &Gpu, p: Panel) -> bool {
    let pipe = p.pipe * 0x1000;
    for a in [0xC6040, 0xC6044, 0xC6048, 0xC604C, 0xC7000] {
        put(g, a);
    }
    for a in [0xC6014, 0xC6018] {
        if saved(g, a) & (1 << 31) != 0 {
            w(g, a, saved(g, a));
            wait_us(200);
        }
    }
    // FDI PLLs on (the chipset's receiver first).
    let (tx, rx, iir) = (0x60100 + pipe, 0xF000C + pipe, 0xF0014 + pipe);
    w(g, rx, (saved(g, rx) & !(1 << 31)) | 1 << 13);
    wait_us(200);
    w(g, tx, (saved(g, tx) & !(1 << 31)) | 1 << 14);
    wait_us(200);
    // The CPU pipe: timings, M/N, source size, panel fitter, then on.
    let cpu = 0x60000 + pipe;
    for a in [cpu, cpu + 4, cpu + 8, cpu + 0xC, cpu + 0x10, cpu + 0x14, cpu + 0x30, cpu + 0x34, cpu + 0x40, cpu + 0x44, 0x6001C + pipe] {
        put(g, a);
    }
    for a in [0x68070, 0x68074, 0x68080] {
        put(g, a + p.pipe * 0x800);
    }
    w(g, 0x70008 + pipe, saved(g, 0x70008 + pipe) | 1 << 31);
    wait_for(g, 0x70008 + pipe, 1 << 30, 1 << 30, 50);
    // FDI training: the transmitter's pattern is in bits 9:8 on Ivy Bridge, 29:28 on Sandy
    // Bridge; the chipset's (Cougar/Panther Point) in bits 9:8. 0 = pattern 1, 1 = pattern 2,
    // 3 = normal.
    let tsh = if g.gen == Gen::Ivb { 8 } else { 28 };
    let swings = [0x00u32, 0x3A, 0x39, 0x38]; // 400 mV 0 dB, 400/6, 600/3.5, 800/0 (i915's SNB-B table)
    let mut locked = false;
    for sw in swings {
        w(g, tx, (r(g, tx) & !(3 << tsh | 0x3F << 22)) | 1 << 31 | sw << 22);
        w(g, rx, (r(g, rx) & !(3 << 8)) | 1 << 31);
        wait_us(150);
        if wait_for(g, iir, 1 << 8, 1 << 8, 2) {
            w(g, iir, 1 << 8);
            locked = true;
            break;
        }
    }
    if locked {
        w(g, tx, (r(g, tx) & !(3 << tsh)) | 1 << tsh);
        w(g, rx, (r(g, rx) & !(3 << 8)) | 1 << 8);
        wait_us(150);
        locked = wait_for(g, iir, 1 << 9, 1 << 9, 2);
        w(g, iir, 1 << 9);
    }
    w(g, tx, (r(g, tx) & !(3 << tsh)) | 3 << tsh);
    w(g, rx, (r(g, rx) & !(3 << 8)) | 3 << 8);
    if !locked {
        kprintln!("intel: the FDI link didn't train");
    }
    // The chipset transcoder.
    let t = 0xE0000 + pipe;
    for a in [t, t + 4, t + 8, t + 0xC, t + 0x10, t + 0x14] {
        put(g, a);
    }
    w(g, 0xF0008 + pipe, saved(g, 0xF0008 + pipe) | 1 << 31);
    wait_for(g, 0xF0008 + pipe, 1 << 30, 1 << 30, 50);
    // The port, panel power, watermarks, the plane, the backlight.
    for a in [0xC7208, 0xC720C, 0xC7210] {
        put(g, a);
    }
    if p.edp {
        put(g, 0x64000);
    } else {
        put(g, 0xE1180);
    }
    w(g, 0xC7204, saved(g, 0xC7204) | 1);
    wait_for(g, 0xC7200, 1 << 31, 1 << 31, 600);
    for a in [0x45100 + p.pipe * 4, 0x45108, 0x4510C, 0x45110] {
        put(g, a);
    }
    for a in [0x70188, 0x70184, 0x70190, 0x701A4, 0x70180, 0x7019C] {
        put(g, a + pipe);
    }
    for a in [0xC8254, 0xC8250, 0x48254, 0x48250] {
        put(g, a);
    }
    locked
}

/// For Settings: the chip and its outputs.
pub fn report() -> Option<Report> {
    REPORT.lock().clone()
}

/// One line for Settings: the outputs and what they show.
pub fn summary() -> Option<String> {
    let r = report()?;
    let outs: Vec<String> = r.outputs.iter().map(|o| format!("{} {}x{}{}", o.kind, o.width, o.height, o.monitor.as_ref().map(|m| format!(" ({})", m)).unwrap_or_default())).collect();
    let back = if r.restorable { "; lights the panel again after deep sleep" } else { "" };
    Some(format!("{}: {}{}", r.chip, if outs.is_empty() { String::from("nothing lit") } else { outs.join(", ") }, back))
}

#[allow(dead_code)]
fn device(g: &Gpu) -> u16 {
    g.device
}

/// What the driver of the chip's engines (`intelgt`) needs, on Sandy and Ivy Bridge.
pub(crate) struct EngineChip {
    /// The registers (mapped).
    pub mmio: u64,
    pub ivb: bool,
    /// The graphics translation table: physical address and size in bytes (4-byte entries).
    pub gtt: (u64, u64),
    /// The aperture (BAR 2): physical address and size.
    pub aperture: Option<(u64, u64)>,
    /// The PCI device number (which size of graphics: Ivy Bridge's smaller "GT1" has a
    /// workaround of its own).
    pub device: u16,
}

pub(crate) fn engine_chip() -> Option<EngineChip> {
    let gl = GPU.lock();
    let g = gl.as_ref()?;
    if !matches!(g.gen, Gen::Snb | Gen::Ivb) {
        return None;
    }
    // The table's size: GGC's GGMS (bits 9:8, in MiB), as `make_picture` reads it.
    let ggc = crate::pci::read16(0, 2, 0, 0x50);
    let bytes = match (ggc >> 8) & 3 {
        1 => 1u64 << 20,
        2 => 2 << 20,
        _ => return None,
    };
    Some(EngineChip { mmio: g.mmio, ivb: g.gen == Gen::Ivb, gtt: (g.bar0.0 + g.bar0.1 / 2, bytes), aperture: g.aperture, device: g.device })
}

// ---- a second monitor (Sandy and Ivy Bridge) ----------------------------------------------------
//
// The firmware lights the laptop's panel (or one monitor) on pipe A and leaves the other outputs
// dark. A monitor plugged into the HDMI or VGA socket (or a docking station's DVI) is lit here on
// pipe B, as i915 does it (ironlake_crtc_enable): the CPU pipe's timings come from the monitor's
// EDID, its pixels cross to the chipset over the FDI link (trained by hand), the chipset's
// transcoder B and one of its two PLLs make the signal, and the HDMI port (in DVI mode: no sound)
// or the VGA DAC sends it. Its picture is Solon's own memory, put into the GPU's address space
// through the graphics translation table. Pipe A isn't touched, but for the low-power
// watermarks, which only work with one pipe running. Every step goes to the log; if a step
// fails, everything lit so far is switched off again.

/// A monitor on an output the firmware left dark.
#[derive(Clone, Debug)]
pub struct Monitor {
    pub name: String,
    /// HDMI (DVI too) on port 'B', 'C' or 'D', or VGA ('V').
    pub port: char,
    pub mode: Mode,
    /// What it said about itself (empty: nothing), and the fastest pixel clock its socket
    /// sends (kHz): for another refresh rate (Settings > Display).
    pub edid: Vec<u8>,
    pub max_khz: u32,
    /// An HDMI monitor that takes sound: its description for the sound card (ELD), and
    /// whether it has speakers (else only a headphone jack).
    pub eld: Option<(Vec<u8>, bool)>,
}

/// A monitor's picture timing (from its EDID).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub clock_khz: u32,
    pub hact: u32,
    pub hss: u32,
    pub hse: u32,
    pub htot: u32,
    pub vact: u32,
    pub vss: u32,
    pub vse: u32,
    pub vtot: u32,
    pub hpos: bool,
    pub vpos: bool,
}

impl Mode {
    pub fn hz(&self) -> u32 {
        (self.clock_khz as u64 * 1000 / (self.htot as u64 * self.vtot as u64).max(1)) as u32
    }

    fn from_timing(t: crate::edid::Timing) -> Mode {
        Mode { clock_khz: t.clock_khz, hact: t.hact, hss: t.hss, hse: t.hse, htot: t.htot, vact: t.vact, vss: t.vss, vse: t.vse, vtot: t.vtot, hpos: t.hpos, vpos: t.vpos }
    }
}

/// What a socket that sends at most `max_khz` can show.
fn fits_socket(t: &crate::edid::Timing, max_khz: u32) -> bool {
    t.clock_khz <= max_khz && t.hact <= 4096 && t.vact <= 4096 && t.hact >= 640 && fdi_lanes(t.clock_khz) <= 4
}

/// The timing to light a monitor with, from everything its EDID offers (`edid::timings`):
/// at the refresh rate Settings > Display asks for (the biggest picture the socket sends,
/// at the rate nearest it), or by itself its preferred timing if the socket sends that, else
/// the biggest picture at the rate nearest 60 Hz (not only its first few timings: a 1440p
/// monitor on an HDMI socket that stops at 1080p gets 1080p, not 1024 x 768). `size`: only
/// that size. The old choice if the EDID gives nothing.
fn monitor_mode(e: &[u8], max_khz: u32, size: Option<(u32, u32)>) -> Option<Mode> {
    let want = crate::display::REFRESH.load(Relaxed);
    let fits = |t: &crate::edid::Timing| fits_socket(t, max_khz);
    let all = crate::edid::timings(e);
    let pref = all.first().copied().filter(|t| fits(t) && size.is_none_or(|s| (t.hact, t.vact) == s));
    let chosen = match (want, pref) {
        (0, Some(p)) => Some(p),
        (0, None) => crate::edid::pick(e, 6000, size, fits),
        (hz, _) => crate::edid::pick(e, hz, size, fits),
    };
    chosen.map(Mode::from_timing).or_else(|| if size.is_none() { edid_mode(e, max_khz) } else { None })
}

/// The second monitor's picture: Solon's memory, where the GPU sees it (its address in the
/// graphics translation table) and where the processor writes it.
struct Picture {
    mem: crate::memory::Dma,
    gtt_off: u32,
    w: u32,
    h: u32,
    pitch: u32,
    virt: u64,
}

/// The monitor Solon lit, and its picture (kept for good once the desktop draws on it).
struct Lit {
    name: String,
    port: char,
    monitor: Monitor,
    pic: Picture,
    /// A second picture, shown in turn with the first (no tearing), once asked for.
    flip: Option<Picture>,
    w: u32,
    h: u32,
    /// What lighting it turned on (to turn off again for another refresh rate).
    steps: LitSteps,
}

/// The steps that lit a monitor, by the graphics' generation.
#[derive(Clone)]
enum LitSteps {
    Ivb(Steps),
    Hsw(HswSteps),
    Skl(SklSteps),
}

/// Light monitor `m` on picture `pic`, by the generation's steps (undone if one fails).
fn light_on(g: &Gpu, m: &Monitor, pic: &Picture) -> Result<LitSteps, String> {
    if matches!(g.gen, Gen::Hsw | Gen::Bdw) {
        let mut st = HswSteps::default();
        return match hsw_light(g, m, &mut st, pic) {
            Ok(()) => Ok(LitSteps::Hsw(st)),
            Err(e) => {
                hsw_undo(g, &st);
                Err(e)
            }
        };
    }
    if g.gen == Gen::Skl {
        let mut st = SklSteps::default();
        return match skl_light(g, m, &mut st, pic) {
            Ok(()) => Ok(LitSteps::Skl(st)),
            Err(e) => {
                skl_undo(g, &st);
                Err(e)
            }
        };
    }
    let mut st = Steps::default();
    match light_steps(g, m, &mut st, pic) {
        Ok(()) => Ok(LitSteps::Ivb(st)),
        Err(e) => {
            undo(g, &st);
            Err(e)
        }
    }
}

fn light_off(g: &Gpu, st: &LitSteps) {
    match st {
        LitSteps::Ivb(s) => undo(g, s),
        LitSteps::Hsw(s) => hsw_undo(g, s),
        LitSteps::Skl(s) => skl_undo(g, s),
    }
}

/// Settings > Display asks for another refresh rate: the monitor Solon lit, lit again at
/// the rate nearest it that its EDID offers at the same size (the desktop's picture stays as
/// it is). What happened, or None if Solon lit no monitor here.
pub fn set_refresh(_want: u32) -> Option<String> {
    let gl = GPU.lock();
    let g = gl.as_ref()?;
    let mut ll = LIT.lock();
    let lit = ll.as_mut()?;
    if lit.monitor.edid.is_empty() {
        return Some(format!("\"{}\" didn't say what it can show: its refresh rate stays", lit.name));
    }
    let Some(mode) = monitor_mode(&lit.monitor.edid, lit.monitor.max_khz, Some((lit.w, lit.h))) else {
        return Some(format!("\"{}\" has no other timing at {}x{}", lit.name, lit.w, lit.h));
    };
    if mode == lit.monitor.mode {
        return Some(format!("\"{}\" stays at {} Hz", lit.name, mode.hz()));
    }
    let was = lit.monitor.mode;
    // (Showing the second of its two pictures: shown again after.)
    let surf = (lit.flip.is_some() && g.gen != Gen::Skl).then(|| r(g, 0x7119C));
    light_off(g, &lit.steps);
    let mut m = lit.monitor.clone();
    m.mode = mode;
    let msg = match light_on(g, &m, &lit.pic) {
        Ok(st) => {
            lit.steps = st;
            lit.monitor = m;
            format!("\"{}\" now at {}x{}, {} Hz (was {} Hz)", lit.name, mode.hact, mode.vact, mode.hz(), was.hz())
        }
        Err(e) => {
            // Back as it was.
            match light_on(g, &lit.monitor, &lit.pic) {
                Ok(st) => lit.steps = st,
                Err(e2) => kprintln!("intel: \"{}\" couldn't be lit again as it was: {}", lit.name, e2),
            }
            format!("\"{}\" couldn't change to {} Hz ({}); it stays at {} Hz", lit.name, mode.hz(), e, was.hz())
        }
    };
    if let Some(sf) = surf {
        w(g, 0x7119C, sf);
    }
    Some(msg)
}

/// The monitor Solon lit: what it said about itself, its size, and its socket's fastest
/// pixel clock (kHz).
pub fn lit_edid() -> Option<(Vec<u8>, u32, u32, u32)> {
    LIT.lock().as_ref().filter(|l| !l.monitor.edid.is_empty()).map(|l| (l.monitor.edid.clone(), l.w, l.h, l.monitor.max_khz))
}

/// The refresh rate of the monitor Solon lit (whole hertz).
pub fn lit_hz() -> Option<u32> {
    LIT.lock().as_ref().map(|l| l.monitor.mode.hz())
}

/// Whether a timing fits a socket sending at most `max_khz` (for Settings' list).
pub fn fits(t: &crate::edid::Timing, max_khz: u32) -> bool {
    fits_socket(t, max_khz)
}

static FOUND: Mutex<Vec<Monitor>> = Mutex::new(Vec::new());
static LIT: Mutex<Option<Lit>> = Mutex::new(None);
/// Lighting was tried for this monitor (its name and port): not again, unless it's plugged in
/// again.
static TRIED: Mutex<Option<(String, char)>> = Mutex::new(None);
/// When the sockets were last looked at (µs), the hotplug status then, and whether a monitor
/// plugged in since start is waiting to be lit.
static POLL: Mutex<(u64, u32, bool)> = Mutex::new((0, 0, false));

/// HDMI and DisplayPort sockets' hotplug detection on (as i915 does: the firmware may not have),
/// and the VGA socket's: the chipset then tests every 4 seconds whether a monitor's 75 ohm
/// loads hang on the colour lines (i915's ADPA_HOTPLUG_BITS), and says so in two bits.
fn hotplug_on(g: &Gpu) {
    let v = r(g, 0xC4030);
    w(g, 0xC4030, v | 1 << 4 | 1 << 12 | 1 << 20);
    let adpa = r(g, 0xE1100);
    let want = 1 << 23 | 1 << 22 | 1 << 21 | 1 << 20 | 1 << 18; // on, 128 ms, 10 ms warm-up, every 4 s, 50%
    if adpa & 0x00FE_0000 != want {
        w(g, 0xE1100, (adpa & !0x03FF_0000) | want);
    }
}

/// What the VGA socket's load test last found: 0 nothing, 3 a colour monitor, 2 a mono one.
fn vga_sense(g: &Gpu) -> u32 {
    (r(g, 0xE1100) >> 24) & 3
}

/// Looks in a row at which the VGA socket had a monitor's load on it but no EDID came back
/// (a cable or switch box without the data lines): after three, it's lit at 1024 x 768.
static VGA_LOADED: AtomicU32 = AtomicU32::new(0);
/// What the last look found on VGA (0 nothing, 1 a load only, 2 an EDID), to log changes.
static VGA_STATE: AtomicU32 = AtomicU32::new(0);

/// The ports' plugged-in status (CPT/PPT SDEISR: B 21, C 22, D 23, VGA 19).
fn plugged_bits(g: &Gpu) -> u32 {
    r(g, 0xC4000) & (1 << 19 | 1 << 21 | 1 << 22 | 1 << 23)
}

/// The best timing a monitor's EDID offers that this output can send: its detailed timings in
/// order (the first is its preferred one), else a standard mode it lists.
fn edid_mode(e: &[u8], max_khz: u32) -> Option<Mode> {
    let fits = |m: &Mode| m.clock_khz <= max_khz && m.hact <= 4096 && m.vact <= 4096 && m.hact >= 640 && fdi_lanes(m.clock_khz) <= 4;
    for k in 0..4 {
        let d = &e[54 + k * 18..72 + k * 18];
        let clock = (d[0] as u32 | (d[1] as u32) << 8) * 10;
        if clock == 0 || d[17] & 0x80 != 0 {
            continue; // a descriptor (name, ranges), or interlaced
        }
        let hact = d[2] as u32 | (d[4] as u32 & 0xF0) << 4;
        let hbl = d[3] as u32 | (d[4] as u32 & 0x0F) << 8;
        let vact = d[5] as u32 | (d[7] as u32 & 0xF0) << 4;
        let vbl = d[6] as u32 | (d[7] as u32 & 0x0F) << 8;
        let hso = d[8] as u32 | (d[11] as u32 & 0xC0) << 2;
        let hsw = d[9] as u32 | (d[11] as u32 & 0x30) << 4;
        let vso = (d[10] as u32) >> 4 | (d[11] as u32 & 0x0C) << 2;
        let vsw = (d[10] as u32 & 0x0F) | (d[11] as u32 & 0x03) << 4;
        let digital = d[17] & 0x18 == 0x18;
        let m = Mode {
            clock_khz: clock,
            hact,
            hss: hact + hso,
            hse: hact + hso + hsw,
            htot: hact + hbl,
            vact,
            vss: vact + vso,
            vse: vact + vso + vsw,
            vtot: vact + vbl,
            hpos: digital && d[17] & 2 != 0,
            vpos: digital && d[17] & 4 != 0,
        };
        if m.hse <= m.htot && m.vse <= m.vtot && fits(&m) {
            return Some(m);
        }
    }
    // The established timings: 1024 x 768 or 800 x 600 at 60 Hz (VESA), else 640 x 480.
    let dmt = |c, ha, hs, he, ht, va, vs, ve, vt, p| Mode { clock_khz: c, hact: ha, hss: hs, hse: he, htot: ht, vact: va, vss: vs, vse: ve, vtot: vt, hpos: p, vpos: p };
    Some(if e[36] & 0x08 != 0 {
        dmt(65000, 1024, 1048, 1184, 1344, 768, 771, 777, 806, false)
    } else if e[35] & 0x01 != 0 {
        dmt(40000, 800, 840, 968, 1056, 600, 601, 605, 628, true)
    } else {
        dmt(25175, 640, 656, 752, 800, 480, 490, 492, 525, false)
    })
}

/// FDI lanes a pixel clock needs (24 bits a pixel, 5% to spare, 2.7 GHz lanes), as i915 works it.
fn fdi_lanes(clock_khz: u32) -> u32 {
    let bps = clock_khz as u64 * 24 * 21 / 20;
    bps.div_ceil(270_000 * 8) as u32
}

/// Monitors on the outputs the firmware left dark: HDMI ports the board has (their "detected"
/// strap), and VGA, each asked for its EDID on its GMBUS pin.
fn find_monitors(g: &Gpu, log: bool) -> Vec<Monitor> {
    // (Haswell and Broadwell have Skylake's ports, straps and I2C pins.)
    if matches!(g.gen, Gen::Hsw | Gen::Bdw | Gen::Skl) {
        return skl_find(g, log);
    }
    let mut found = Vec::new();
    let mut have = Vec::new();
    // The ports' "detected" straps; some firmware leaves them all clear (the Latitude E6530's
    // does), and then all three are asked (only a monitor that answers is ever lit).
    let any_strap = [0xE1140u32, 0xE1150, 0xE1160].iter().any(|&reg| r(g, reg) & (1 << 2) != 0);
    for (port, reg, pin) in [('B', 0xE1140u32, 5u32), ('C', 0xE1150, 4), ('D', 0xE1160, 6)] {
        let v = r(g, reg);
        if (any_strap && v & (1 << 2) == 0) || v & (1 << 31) != 0 {
            continue; // not on this board, or lit by the firmware
        }
        have.push(format!("HDMI {}", port));
        if let Some(e) = gmbus_edid(g, pin) {
            let name = edid_name(&e).unwrap_or_else(|| format!("The monitor on HDMI {}", port));
            let eld = crate::nvidia::audio::eld_from_edid(&e);
            match monitor_mode(&e, 225_000, None) {
                Some(mode) => found.push(Monitor { name, port, mode, eld, edid: e.clone(), max_khz: 225_000 }),
                None => kprintln!("intel: \"{}\" on HDMI {} has no mode Solon can send", name, port),
            }
        }
    }
    if r(g, 0xE1100) & (1 << 31) == 0 {
        have.push(String::from("VGA"));
        let sense = vga_sense(g);
        let state = if let Some(e) = gmbus_edid(g, 2) {
            VGA_LOADED.store(0, Relaxed);
            let name = edid_name(&e).unwrap_or_else(|| String::from("The monitor on VGA"));
            if let Some(mode) = monitor_mode(&e, 350_000, None) {
                found.push(Monitor { name, port: 'V', mode, eld: None, edid: e.clone(), max_khz: 350_000 });
            }
            2
        } else if sense != 0 {
            // No EDID, but a monitor's load: the mode every monitor shows.
            if VGA_LOADED.fetch_add(1, Relaxed) + 1 >= 3 {
                let mode = Mode { clock_khz: 65000, hact: 1024, hss: 1048, hse: 1184, htot: 1344, vact: 768, vss: 771, vse: 777, vtot: 806, hpos: false, vpos: false };
                found.push(Monitor { name: String::from("The monitor on VGA"), port: 'V', mode, eld: None, edid: Vec::new(), max_khz: 350_000 });
            }
            1
        } else {
            VGA_LOADED.store(0, Relaxed);
            0
        };
        if VGA_STATE.swap(state, Relaxed) != state && !log {
            kprintln!(
                "intel: VGA socket: {}",
                match state {
                    2 => "a monitor answers",
                    1 => "a monitor's load on the colour lines, but it doesn't say what it is (no EDID)",
                    _ => "nothing there now",
                }
            );
        }
    }
    if log {
        let dp: Vec<String> = [('B', 0xE4100u32), ('C', 0xE4200), ('D', 0xE4300)].iter().filter(|p| r(g, p.1) & (1 << 2) != 0).map(|p| format!("{}", p.0)).collect();
        kprintln!(
            "intel: dark outputs {}; DisplayPort straps {}; plugged-in status {:#x} (SDEISR {:#010x}, hotplug {:#010x}, FDI C {:#x}); VGA load test {} (ADPA {:#010x})",
            if have.is_empty() { String::from("none") } else { have.join(", ") },
            if dp.is_empty() { String::from("none") } else { dp.join(" ") },
            plugged_bits(g),
            r(g, 0xC4000),
            r(g, 0xC4030),
            r(g, 0xF200C),
            vga_sense(g),
            r(g, 0xE1100)
        );
        if found.is_empty() {
            kprintln!("intel: no monitor answers on those sockets");
        }
        for m in &found {
            kprintln!(
                "intel: second monitor \"{}\" on {}: {}x{} at {} Hz ({} MHz)",
                m.name,
                if m.port == 'V' { String::from("VGA") } else { format!("HDMI {}", m.port) },
                m.mode.hact,
                m.mode.vact,
                m.mode.hz(),
                m.mode.clock_khz / 1000
            );
        }
    }
    found
}

/// For the saved diagnostics: what's on the sockets at this moment, in the log.
pub fn log_sockets() {
    let gl = GPU.lock();
    let Some(g) = gl.as_ref() else { return };
    if !g.gen.lights_second() {
        return;
    }
    match LIT.lock().as_ref() {
        Some(l) => kprintln!("intel: second monitor \"{}\" on {} is lit at {}x{}", l.name, port_name(l.port), l.w, l.h),
        None => {
            find_monitors(g, true);
        }
    }
}

/// A monitor plugged in that nothing shows a picture on yet: its name and resolution.
pub fn waiting() -> Option<(String, (u32, u32))> {
    if LIT.lock().is_some() {
        return None;
    }
    FOUND.lock().first().map(|m| (m.name.clone(), (m.mode.hact, m.mode.vact)))
}

/// The second monitor's picture, once lit: (CPU address, width, height, bytes a row), pixels
/// X8R8G8B8.
pub fn second_screen() -> Option<(u64, u32, u32, u32)> {
    LIT.lock().as_ref().map(|l| (l.pic.virt, l.w, l.h, l.pic.pitch))
}

pub fn second_name() -> Option<String> {
    LIT.lock().as_ref().map(|l| l.name.clone())
}

/// Called about every second from the main loop while there's one screen: a monitor plugged
/// in since the last look (the HDMI sockets' hotplug status changed; VGA has none, so its EDID
/// is asked for every few seconds). True once when there's a new one to light.
pub fn plugged_in(now_us: u64) -> bool {
    let gl = GPU.lock();
    let Some(g) = gl.as_ref() else { return false };
    if !g.gen.lights_second() || LIT.lock().is_some() {
        return false;
    }
    let mut p = POLL.lock();
    if now_us < p.0 + 1_000_000 {
        return false;
    }
    let first = p.0 == 0;
    // (Not while a monitor waits: reading its EDID again takes a moment.)
    let ask_vga = (now_us / 1_000_000) % 4 == 0 && FOUND.lock().is_empty();
    p.0 = now_us;
    let bits = plugged_bits(g);
    let changed = bits != p.1;
    p.1 = bits;
    if first || !(changed || ask_vga) {
        return core::mem::take(&mut p.2);
    }
    let found = find_monitors(g, changed);
    let tried = TRIED.lock().clone();
    let new = found.first().is_some_and(|m| tried.as_ref() != Some(&(m.name.clone(), m.port)));
    if found.is_empty() {
        *TRIED.lock() = None; // unplugged: a monitor plugged in again gets another try
    }
    *FOUND.lock() = found;
    new
}

/// Light the waiting monitor (pipe B). Says what happened, for the log and the diagnostics.
pub fn light_second() -> String {
    let gl = GPU.lock();
    let Some(g) = gl.as_ref() else { return String::from("no Intel graphics") };
    if !g.gen.lights_second() {
        return String::from("Solon lights a second monitor on Sandy Bridge to Comet Lake graphics only (so far)");
    }
    if LIT.lock().is_some() {
        return String::from("the second monitor is already lit");
    }
    let Some(m) = FOUND.lock().first().cloned() else { return String::from("no second monitor found on the HDMI or VGA socket") };
    *TRIED.lock() = Some((m.name.clone(), m.port));
    let t0 = crate::cpu::now_us();
    match light(g, &m) {
        Ok(lit) => {
            let msg = format!("lit \"{}\" on {} at {}x{}, {} Hz ({} ms)", m.name, port_name(m.port), lit.w, lit.h, m.mode.hz(), (crate::cpu::now_us() - t0) / 1000);
            *LIT.lock() = Some(lit);
            format!("intel: {}", msg)
        }
        Err(e) => format!("intel: couldn't light \"{}\" on {}: {}", m.name, port_name(m.port), e),
    }
}

fn port_name(port: char) -> String {
    if port == 'V' { String::from("VGA") } else { format!("HDMI {}", port) }
}

/// The PCH PLL's dividers for a pixel clock (i915's ilk_limits_dac, 120 MHz reference):
/// (n, m1, m2, p1, p2) nearest the clock.
fn pch_dividers(clock_khz: u32) -> Option<(u32, u32, u32, u32, u32)> {
    let p2 = if clock_khz < 225_000 { 10 } else { 5 };
    let mut best: Option<((u32, u32, u32, u32, u32), u64)> = None;
    for m1 in 12..=22u32 {
        for m2 in 5..=9u32 {
            for n in 1..=5u32 {
                for p1 in 1..=8u32 {
                    let m = 5 * (m1 + 2) + (m2 + 2);
                    let p = p1 * p2;
                    if !(79..=127).contains(&m) || !(5..=80).contains(&p) {
                        continue;
                    }
                    let vco = 120_000u64 * m as u64 / (n + 2) as u64;
                    if !(1_760_000..=3_510_000).contains(&vco) {
                        continue;
                    }
                    let dot = vco / p as u64;
                    if !(25_000..=350_000).contains(&dot) {
                        continue;
                    }
                    let err = dot.abs_diff(clock_khz as u64);
                    if best.is_none_or(|b| err < b.1) {
                        best = Some(((n, m1, m2, p1, p2), err));
                    }
                }
            }
        }
    }
    best.filter(|b| b.1 * 200 < clock_khz as u64).map(|b| b.0) // within 0.5%
}

/// A data or link M/N pair as i915 reduces it (N a power of two up to 2^23, both 24 bits).
fn m_n(m: u64, n: u64) -> (u32, u32) {
    let mut nn = n.next_power_of_two().min(0x80_0000);
    let mut mm = m * nn / n;
    while mm > 0xFF_FFFF || nn > 0xFF_FFFF {
        mm >>= 1;
        nn >>= 1;
    }
    (mm as u32, nn as u32)
}

/// Write back what the processor's caches hold of a range (the display engine doesn't look in
/// them).
fn flush_cache(addr: u64, len: usize) {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let mut a = addr & !63;
        while a < addr + len as u64 {
            core::arch::x86_64::_mm_clflush(a as *const u8);
            a += 64;
        }
        core::arch::x86_64::_mm_mfence();
    }
    #[cfg(target_arch = "aarch64")]
    crate::cpu::flush_range(addr, len);
}

/// What `light` switched on so far, to switch it off again if a later step fails.
#[derive(Default, Clone)]
struct Steps {
    lp_wm: Option<[u32; 3]>,
    fdi_pll: bool,
    pipe: bool,
    fdi: bool,
    dpll: Option<u32>,
    trans: bool,
    port: Option<u32>,
    plane: bool,
}

fn light(g: &Gpu, m: &Monitor) -> Result<Lit, String> {
    let pic = make_picture(g, &m.mode, 0)?;
    let steps = light_on(g, m, &pic)?;
    Ok(Lit { name: m.name.clone(), port: m.port, monitor: m.clone(), w: pic.w, h: pic.h, pic, flip: None, steps })
}

/// After deep sleep (the display engine was reset): pipe B lit again, showing the same picture.
fn relight(g: &Gpu, lit: &Lit) {
    map_picture(g, &lit.pic);
    if let Some(f) = &lit.flip {
        map_picture(g, f);
    }
    if matches!(g.gen, Gen::Hsw | Gen::Bdw) {
        let mut st = HswSteps::default();
        match hsw_light(g, &lit.monitor, &mut st, &lit.pic) {
            Ok(()) => kprintln!("intel: \"{}\" lit again after deep sleep", lit.name),
            Err(e) => {
                hsw_undo(g, &st);
                kprintln!("intel: \"{}\" not lit again after deep sleep: {}", lit.name, e);
            }
        }
        return;
    }
    if g.gen == Gen::Skl {
        let mut st = SklSteps::default();
        match skl_light(g, &lit.monitor, &mut st, &lit.pic) {
            Ok(()) => kprintln!("intel: \"{}\" lit again after deep sleep", lit.name),
            Err(e) => {
                skl_undo(g, &st);
                kprintln!("intel: \"{}\" not lit again after deep sleep: {}", lit.name, e);
            }
        }
        return;
    }
    let mut st = Steps::default();
    match light_steps(g, &lit.monitor, &mut st, &lit.pic) {
        Ok(()) => kprintln!("intel: \"{}\" lit again after deep sleep", lit.name),
        Err(e) => {
            undo(g, &st);
            kprintln!("intel: \"{}\" not lit again after deep sleep: {}", lit.name, e);
        }
    }
}

/// Memory for the picture, in the GPU's address space after the firmware's own picture.
fn make_picture(g: &Gpu, md: &Mode, slot: u32) -> Result<Picture, String> {
    let pitch = (md.hact * 4).next_multiple_of(64);
    let bytes = pitch as usize * md.vact as usize;
    // (8 MiB to spare: the firmware's picture may have been set up bigger than it's shown.)
    let fw_pipe = g.panel.map_or(0, |p| p.pipe) * 0x1000;
    let fw_surf = r(g, 0x7019C + fw_pipe) & !0xFFF;
    let fw_size = r(g, 0x70188 + fw_pipe) as u64 * ((r(g, 0x6001C + fw_pipe) & 0xFFF) + 1) as u64;
    // (A second picture to show in turn, `slot` 1, right after the first.)
    let gtt_off = ((fw_surf as u64 + fw_size).next_multiple_of(0x10_0000) + 0x80_0000 + slot as u64 * (bytes as u64).next_multiple_of(0x10_0000)) as u32;
    // The table's size (GGC's GGMS: Sandy/Ivy Bridge bits 9:8 in MiB, 4-byte entries;
    // Broadwell and later bits 7:6, 1 << n MiB, 8-byte entries).
    let ggc = crate::pci::read16(0, 2, 0, 0x50);
    let (gtt_bytes, entry) = if g.gen.gtt64() {
        let n = (ggc >> 6) & 3;
        (if n == 0 { 0 } else { 1u64 << (20 + n) }, 8u64)
    } else {
        (match (ggc >> 8) & 3 {
            1 => 1u64 << 20,
            2 => 2 << 20,
            _ => 0,
        }, 4u64)
    };
    let pages = bytes.div_ceil(4096);
    if gtt_off as u64 / 4096 * entry + pages as u64 * entry > gtt_bytes {
        return Err(format!("no room in the graphics translation table ({} KiB, GGC {:#x})", gtt_bytes / 1024, crate::pci::read16(0, 2, 0, 0x50)));
    }
    let mem = crate::memory::Dma::new(pages * 4096, 0x4_0000);
    flush_cache(mem.ptr::<u8>() as u64, pages * 4096);
    let mut pic = Picture { mem, gtt_off, w: md.hact, h: md.vact, pitch, virt: 0 };
    map_picture(g, &pic);
    // The processor writes the picture through the aperture (write-combined), or else
    // straight to the memory.
    let virt = match g.aperture {
        Some((ap, size)) if gtt_off as u64 + bytes as u64 <= size => crate::memory::map_wc(ap + gtt_off as u64, bytes as u64),
        _ => crate::memory::map_wc(pic.mem.phys(), bytes as u64),
    };
    unsafe { core::ptr::write_bytes(virt as *mut u8, 0, bytes) };
    kprintln!("intel: picture {}x{} ({} bytes a row) at GPU address {:#x}, memory {:#x}, GTT {} KiB, aperture {:?}", md.hact, md.vact, pitch, gtt_off, pic.mem.phys(), gtt_bytes / 1024, g.aperture.map(|a| a.1 >> 20));
    pic.virt = virt;
    Ok(pic)
}

/// The picture's pages in the graphics translation table (uncached: the display engine doesn't
/// look in the processor's caches).
fn map_picture(g: &Gpu, pic: &Picture) {
    let pages = (pic.pitch as usize * pic.h as usize).div_ceil(4096);
    let first = pic.gtt_off as u64 / 4096;
    if g.gen.gtt64() {
        // Broadwell and later: 8-byte entries, the address with present and the uncached
        // page attributes (PWT, PCD).
        let gtt = crate::memory::map_mmio(g.bar0.0 + g.bar0.1 / 2, (first + pages as u64) * 8 + 0x1000);
        for k in 0..pages as u64 {
            let pa = pic.mem.phys() + k * 4096;
            unsafe { write_volatile((gtt + (first + k) * 8) as *mut u64, pa | 1 << 4 | 1 << 3 | 1 << 1 | 1) };
        }
        let _ = unsafe { read_volatile((gtt + (first + pages as u64 - 1) * 8) as *const u64) };
        w(g, 0x101008, 1);
        let _ = r(g, 0x101008);
        return;
    }
    let gtt = crate::memory::map_mmio(g.bar0.0 + g.bar0.1 / 2, (first + pages as u64) * 4 + 0x1000);
    for k in 0..pages as u64 {
        let pa = pic.mem.phys() + k * 4096;
        // Valid and uncached: Sandy and Ivy Bridge say "uncached" with bit 1; on Haswell
        // bits 1 to 3 choose a cache and none set is uncached (i915's hsw_pte_encode).
        let pte = if g.gen == Gen::Hsw { (pa as u32 & 0xFFFF_F000) | ((pa >> 28) as u32 & 0x7F0) | 1 } else { (pa as u32 & 0xFFFF_F000) | ((pa >> 28) as u32 & 0xFF0) | 1 << 1 | 1 };
        unsafe { write_volatile((gtt + (first + k) * 4) as *mut u32, pte) };
    }
    let _ = unsafe { read_volatile((gtt + (first + pages as u64 - 1) * 4) as *const u32) };
    w(g, 0x101008, 1); // GFX_FLSH_CNTL: the GPU forgets old translations
    let _ = r(g, 0x101008);
}

/// Switch off what was lit, last first.
fn undo(g: &Gpu, st: &Steps) {
    if st.plane {
        w(g, 0x71180, 0);
        w(g, 0x7119C, 0);
    }
    if let Some(reg) = st.port {
        w(g, reg, r(g, reg) & !(1 << 31));
    }
    if st.trans {
        w(g, 0xF1008, r(g, 0xF1008) & !(1 << 31));
        wait_for(g, 0xF1008, 1 << 30, 0, 50);
    }
    if st.fdi || st.fdi_pll {
        w(g, 0x61100, r(g, 0x61100) & !(1 << 31 | 1 << 14));
        w(g, 0xF100C, r(g, 0xF100C) & !(1 << 31 | 1 << 13 | 1 << 4));
    }
    if st.pipe {
        w(g, 0x71008, r(g, 0x71008) & !(1 << 31));
        wait_for(g, 0x71008, 1 << 30, 0, 50);
    }
    if let Some(pll) = st.dpll {
        w(g, 0xC7000, r(g, 0xC7000) & !(1 << 7 | 1 << 4));
        w(g, 0xC6014 + pll * 4, r(g, 0xC6014 + pll * 4) & !(1 << 31));
    }
    if let Some(lp) = st.lp_wm {
        for (k, reg) in [0x45108u32, 0x4510C, 0x45110].iter().enumerate() {
            w(g, *reg, lp[k]);
        }
    }
    kprintln!("intel: pipe B switched off again");
}

fn light_steps(g: &Gpu, m: &Monitor, st: &mut Steps, pic: &Picture) -> Result<(), String> {
    let md = m.mode;
    let (pitch, gtt_off) = (pic.pitch, pic.gtt_off);
    let hdmi = m.port != 'V';
    let ivb = g.gen == Gen::Ivb;
    kprintln!(
        "intel: lighting \"{}\" on {}: {} MHz, h {} {} {} {}, v {} {} {} {}, sync {}{}",
        m.name,
        port_name(m.port),
        md.clock_khz / 1000,
        md.hact,
        md.hss,
        md.hse,
        md.htot,
        md.vact,
        md.vss,
        md.vse,
        md.vtot,
        if md.hpos { "+h" } else { "-h" },
        if md.vpos { "+v" } else { "-v" }
    );
    // Pipe B and transcoder B must be free.
    if r(g, 0x71008) & (1 << 31) != 0 || r(g, 0xF1008) & (1 << 31) != 0 {
        return Err(String::from("pipe B is already in use"));
    }
    // The chipset's reference clock (120 MHz, not spread) that the PLL needs.
    let dref = r(g, 0xC6200);
    kprintln!("intel: reference clocks {:#06x}, PLL select {:#010x}, PLLs {:#010x} {:#010x}", dref, r(g, 0xC7000), r(g, 0xC6014), r(g, 0xC6018));
    if dref & (3 << 9) == 0 {
        w(g, 0xC6200, dref | 2 << 9);
        let _ = r(g, 0xC6200);
        wait_us(200);
        kprintln!("intel: the non-spread reference clock switched on");
    }
    // FDI lanes: Ivy Bridge shares pipe B's four with pipe C (more than two need C's off).
    let lanes = fdi_lanes(md.clock_khz).max(1);
    if ivb {
        let chicken = r(g, 0xC2000);
        if lanes > 2 && chicken & (1 << 12) != 0 {
            if r(g, 0xF200C) & (1 << 31) != 0 {
                return Err(format!("{} FDI lanes needed, but pipe C has two of them", lanes));
            }
            w(g, 0xC2000, chicken & !(1 << 12));
            let _ = r(g, 0xC2000);
        }
    }
    // A free PCH PLL: the one transcoder A doesn't use.
    let sel = r(g, 0xC7000);
    let a_uses = (sel & (1 << 3) != 0).then_some(sel & 1);
    let pll = match a_uses {
        Some(1) => 0,
        Some(_) => 1,
        None if r(g, 0xC6014) & (1 << 31) == 0 => 0,
        None => 1,
    };
    // (Transcoder C on it would be a third monitor; after deep sleep it's on for pipe B already.)
    if sel & (1 << 11) != 0 && (sel >> 8) & 1 == pll {
        return Err(format!("PCH PLL {} is in use", if pll == 0 { 'A' } else { 'B' }));
    }
    let (n, m1, m2, p1, p2) = pch_dividers(md.clock_khz).ok_or_else(|| format!("no PLL setting for {} kHz", md.clock_khz))?;
    let mtot = 5 * (m1 + 2) + (m2 + 2);
    let mut fp = n << 16 | m1 << 8 | m2;
    if mtot < 21 * n {
        fp |= 3 << 22;
    }
    let dpll = 1 << 31 | if hdmi { 1 << 30 } else { 0 } | 1 << 26 | (1 << (p1 - 1)) << 16 | (1 << (p1 - 1)) | if p2 == 5 { 1 << 24 } else { 0 };
    kprintln!("intel: PLL {}: n {} m1 {} m2 {} p1 {} p2 {} ({} kHz), FP {:#x}, DPLL {:#x}; {} FDI lanes", if pll == 0 { 'A' } else { 'B' }, n, m1, m2, p1, p2, 120_000 * mtot / (n + 2) / (p1 * p2), fp, dpll, lanes);
    w(g, 0xC6040 + pll * 8, fp);
    w(g, 0xC6044 + pll * 8, fp);

    // CPU transcoder B: timings, source size, FDI M/N; the pipe set up (8 bits a colour).
    let tim = [
        (md.hact - 1) | (md.htot - 1) << 16,
        (md.hact - 1) | (md.htot - 1) << 16,
        (md.hss - 1) | (md.hse - 1) << 16,
        (md.vact - 1) | (md.vtot - 1) << 16,
        (md.vact - 1) | (md.vtot - 1) << 16,
        (md.vss - 1) | (md.vse - 1) << 16,
    ];
    for (k, v) in tim.iter().enumerate() {
        w(g, 0x61000 + k as u32 * 4, *v);
    }
    w(g, 0x61028, 0);
    w(g, 0x6101C, (md.hact - 1) << 16 | (md.vact - 1));
    let (dm, dn) = m_n(24 * md.clock_khz as u64, 270_000 * lanes as u64 * 8);
    let (lm, ln) = m_n(md.clock_khz as u64, 270_000);
    w(g, 0x61030, 63 << 25 | dm);
    w(g, 0x61034, dn);
    w(g, 0x61040, lm);
    w(g, 0x61044, ln);
    w(g, 0x71008, 0);
    // The port set up (not on yet): HDMI in DVI mode, or VGA; pipe B; the sync polarities.
    let sync = if md.hpos { 1 << 3 } else { 0 } | if md.vpos { 1 << 4 } else { 0 };
    let port_reg = match m.port {
        'B' => 0xE1140,
        'C' => 0xE1150,
        'D' => 0xE1160,
        _ => 0xE1100,
    };
    // A monitor that takes sound: HDMI mode (not DVI) with audio on, and the AVI infoframe
    // HDMI wants (transcoder B's data island packets).
    let audio = hdmi && m.eld.is_some();
    let port_val = if hdmi { 2 << 10 | 1 << 29 | sync | if audio { 1 << 9 | 1 << 6 } else { 0 } } else { (r(g, 0xE1100) & 0x0FFE_0000) | 1 << 29 | sync };
    w(g, port_reg, port_val);
    st.port = Some(port_reg);
    if audio {
        avi_infoframe(g, &md);
    }

    // FDI PLLs: the chipset's receiver (lanes, from the raw clock to the pixel clock), then the
    // CPU's transmitter.
    let rx = 0xF100Cu32;
    let tx = 0x61100u32;
    let v = r(g, rx) & !(7 << 19 | 7 << 16);
    w(g, rx, v | (lanes - 1) << 19 | 1 << 13);
    let _ = r(g, rx);
    wait_us(200);
    w(g, rx, r(g, rx) | 1 << 4);
    let _ = r(g, rx);
    wait_us(200);
    if r(g, tx) & (1 << 14) == 0 {
        w(g, tx, r(g, tx) | 1 << 14);
        let _ = r(g, tx);
        wait_us(100);
    }
    st.fdi_pll = true;

    // Pipe B's colours straight through (a ramp in its palette), and watermarks for two pipes:
    // the low-power ones off (they need a single pipe), pipe B's own set.
    for i in 0..256u32 {
        w(g, 0x4A800 + i * 4, i << 16 | i << 8 | i);
    }
    let lp = [r(g, 0x45108), r(g, 0x45110 - 4), r(g, 0x45110)];
    st.lp_wm = Some(lp);
    for reg in [0x45110u32, 0x4510C, 0x45108] {
        w(g, reg, r(g, reg) & !(1 << 31));
    }
    // The plane's FIFO level to fetch at: i915's first method, with a generous 2 µs latency.
    let plane_wm = ((md.clock_khz as u64 * 4 * 20).div_ceil(64 * 10_000) as u32 + 2).clamp(8, 127);
    w(g, 0x45104, plane_wm << 16 | 8);
    kprintln!("intel: watermarks: low-power ones off (were {:#x} {:#x} {:#x}), pipe B's plane {}", lp[0], lp[1], lp[2], plane_wm);

    // The pipe on.
    w(g, 0x71008, 1 << 31);
    st.pipe = true;
    if !wait_for(g, 0x71008, 1 << 30, 1 << 30, 50) {
        return Err(String::from("pipe B didn't start"));
    }

    // The chipset side (ironlake_pch_enable): FDI trained, the PLL, transcoder B.
    w(g, 0xF1030, r(g, 0x61030) & (0x3F << 25));
    if !fdi_train(g, lanes) {
        return Err(String::from("the FDI link to the chipset didn't train"));
    }
    st.fdi = true;
    w(g, 0xC7000, (r(g, 0xC7000) | 1 << 7) & !(1 << 4) | if pll == 1 { 1 << 4 } else { 0 });
    w(g, 0xC6014 + pll * 4, dpll);
    let _ = r(g, 0xC6014 + pll * 4);
    wait_us(150);
    w(g, 0xC6014 + pll * 4, dpll);
    let _ = r(g, 0xC6014 + pll * 4);
    wait_us(200);
    st.dpll = Some(pll);
    for (k, v) in tim.iter().enumerate() {
        w(g, 0xE1000 + k as u32 * 4, *v);
    }
    w(g, 0xE1028, 0);
    // Normal pixels over FDI (enhanced framing; Ivy Bridge: error correction too).
    let tsh = if ivb { 8 } else { 28 };
    w(g, tx, (r(g, tx) & !(3 << tsh)) | 3 << tsh | 1 << 18);
    w(g, rx, (r(g, rx) & !(3 << 8)) | 3 << 8 | 1 << 6);
    let _ = r(g, rx);
    wait_us(1000);
    if ivb {
        w(g, rx, r(g, rx) | 1 << 27 | 1 << 26);
    }
    w(g, 0xF1064, r(g, 0xF1064) | 1 << 31); // timing override, before the transcoder (CPT)
    w(g, 0xF1008, r(g, 0xF1008) & !(3 << 21) | 1 << 31);
    st.trans = true;
    if !wait_for(g, 0xF1008, 1 << 30, 1 << 30, 100) {
        return Err(String::from("the chipset's transcoder B didn't start"));
    }

    // The port on, then the plane: 32-bit X8R8G8B8, linear, its memory last (that arms it).
    w(g, port_reg, port_val | 1 << 31);
    let _ = r(g, port_reg);
    if audio {
        audio_on(g, m, &md);
    }
    w(g, 0x71180, 1 << 31 | 6 << 26 | 1 << 14);
    w(g, 0x71188, pitch);
    w(g, 0x71184, 0);
    w(g, 0x711A4, 0);
    w(g, 0x7119C, gtt_off);
    st.plane = true;

    // Running? Pipe B's frame counter must move; underruns are logged.
    if ivb {
        w(g, 0x44040, 1 << 3);
    }
    w(g, 0xC4040, 1 << 3);
    let before = r(g, 0x71040);
    wait_us(80_000);
    let after = r(g, 0x71040);
    kprintln!(
        "intel: pipe B frame counter {} -> {}; FDI RX {:#010x} (IIR {:#x}), transcoder B {:#010x}, port {:#010x}, underruns: pipe {:#x}, transcoder {:#x}",
        before,
        after,
        r(g, rx),
        r(g, 0xF1014),
        r(g, 0xF1008),
        r(g, port_reg),
        if ivb { r(g, 0x44040) } else { 0 },
        r(g, 0xC4040)
    );
    if after == before {
        return Err(String::from("pipe B's frame counter doesn't move"));
    }
    Ok(())
}

/// FDI link training for pipe B, Ivy Bridge's way (ivb_manual_fdi_link_train) or Sandy
/// Bridge's (gen6_fdi_link_train), the chipset being Cougar or Panther Point: pattern 1 until
/// the receiver has bit lock, pattern 2 until symbol lock, trying each voltage swing twice.
fn fdi_train(g: &Gpu, lanes: u32) -> bool {
    let (tx, rx, iir, imr) = (0x61100u32, 0xF100Cu32, 0xF1014u32, 0xF1018u32);
    let ivb = g.gen == Gen::Ivb;
    let tsh = if ivb { 8 } else { 28 };
    w(g, imr, r(g, imr) & !(1 << 9 | 1 << 8));
    let _ = r(g, imr);
    wait_us(150);
    let swings = [0x00u32, 0x3A, 0x39, 0x38];
    for j in 0..swings.len() * 2 {
        // Off first, in case of a retry.
        let auto = if ivb { 1 << 10 } else { 0 };
        w(g, tx, r(g, tx) & !(auto | 3 << tsh | 1 << 31));
        w(g, rx, r(g, rx) & !(1 << 10 | 3 << 8 | 1 << 31));
        // Transmitter: lanes, pattern 1, the swing, composite sync; receiver likewise.
        let v = r(g, tx) & !(7 << 19 | 0x3F << 22);
        w(g, tx, v | (lanes - 1) << 19 | swings[j / 2] << 22 | 1 << 11 | 1 << 31);
        w(g, 0xF1010, 2 << 20 | 0x90); // FDI_RX_MISC: TP1 to TP2 48, delay 90
        w(g, rx, r(g, rx) | 1 << 11 | 1 << 31);
        let _ = r(g, rx);
        wait_us(1);
        let mut bit = false;
        for _ in 0..4 {
            let v = r(g, iir);
            if v & (1 << 8) != 0 || r(g, iir) & (1 << 8) != 0 {
                w(g, iir, v | 1 << 8);
                bit = true;
                break;
            }
            wait_us(1);
        }
        if !bit {
            continue;
        }
        // Pattern 2.
        w(g, tx, (r(g, tx) & !(3 << tsh)) | 1 << tsh);
        w(g, rx, (r(g, rx) & !(3 << 8)) | 1 << 8);
        let _ = r(g, rx);
        wait_us(2);
        for _ in 0..4 {
            let v = r(g, iir);
            if v & (1 << 9) != 0 || r(g, iir) & (1 << 9) != 0 {
                w(g, iir, v | 1 << 9);
                kprintln!("intel: FDI trained (swing setting {})", j / 2);
                return true;
            }
            wait_us(2);
        }
    }
    kprintln!("intel: FDI didn't train (IIR {:#x}, TX {:#010x}, RX {:#010x})", r(g, iir), r(g, tx), r(g, rx));
    false
}

/// Whether this Intel graphics can light a second monitor (Sandy and Ivy Bridge).
pub fn drives_second() -> bool {
    GPU.lock().as_ref().is_some_and(|g| g.gen.lights_second())
}

/// For Settings: the monitor on the HDMI or VGA socket, lit or waiting.
pub fn monitors_line() -> Option<String> {
    if let Some(l) = LIT.lock().as_ref() {
        return Some(format!("{} on {} ({}x{})", l.name, port_name(l.port), l.w, l.h));
    }
    let f = FOUND.lock();
    let m = f.first()?;
    Some(format!("{} on {} ({}x{}, {} Hz)", m.name, port_name(m.port), m.mode.hact, m.mode.vact, m.mode.hz()))
}

/// HDMI's AVI infoframe on transcoder B (CPT: TVIDEO_DIP_CTL/DATA), as i915 sends it: RGB,
/// the picture as coded, the CEA mode number for the usual TV modes.
fn avi_infoframe(g: &Gpu, md: &Mode) {
    let hz = md.hz();
    let vic = match (md.hact, md.vact, hz) {
        (1920, 1080, 59..=61) => 16,
        (1920, 1080, 49..=51) => 31,
        (1280, 720, 59..=61) => 4,
        (1280, 720, 49..=51) => 19,
        (720, 480, 59..=61) => 3,
        (640, 480, 59..=61) => 1,
        _ => 0,
    };
    let mut f = [0u8; 17];
    f[..3].copy_from_slice(&[0x82, 0x02, 13]);
    f[5] = 0x08; // PB2: active format = the picture
    f[7] = vic; // PB4
    f[3] = 0u8.wrapping_sub(f.iter().fold(0u8, |a, &b| a.wrapping_add(b)));
    let (ctl, data) = (0xE1200u32, 0xE1208u32);
    let mut v = r(g, ctl) | 1 << 31 | 1 << 21; // DIP on, AVI on (set together)
    v &= !(3 << 19); // buffer: AVI
    w(g, ctl, v);
    let mut words = [0u32; 8];
    for (i, b) in f.iter().enumerate() {
        words[i / 4] |= (*b as u32) << (8 * (i % 4));
    }
    for wd in words {
        w(g, data, wd);
    }
    w(g, ctl, (v & !(3 << 16)) | 1 << 16); // every frame
}

/// Sound to the HDMI monitor (i915's ilk_audio_codec_enable on CPT): its ELD into the
/// chipset's buffer for transcoder B, marked valid for its port, and the pixel clock the audio
/// timestamps go by. The sound card (hda.rs) then sees a monitor on that port's pin.
fn audio_on(g: &Gpu, m: &Monitor, md: &Mode) {
    let Some((eld, _)) = &m.eld else { return };
    let port = (m.port as u32) - ('A' as u32); // B = 1
    let valid = 1u32 << ((port - 1) * 4);
    let (cfg, cntl, edid, st2) = (0xE5100u32, 0xE51B4u32, 0xE5150u32, 0xE50C0u32);
    w(g, st2, r(g, st2) & !valid);
    w(g, cntl, r(g, cntl) & !(0x1F << 5));
    for ch in eld[..eld.len().min(84)].chunks(4) {
        let mut v = 0u32;
        for (k, b) in ch.iter().enumerate() {
            v |= (*b as u32) << (8 * k);
        }
        w(g, edid, v);
    }
    w(g, st2, r(g, st2) | valid);
    let clock = match md.clock_khz {
        25_175 => 0,
        27_000 => 2,
        27_027 => 3,
        54_000 => 4,
        54_054 => 5,
        74_176 => 6,
        74_250 => 7,
        148_352 => 8,
        148_500 => 9,
        _ => 1, // 25.2 MHz: the default
    };
    w(g, cfg, (r(g, cfg) & !(1 << 29 | 1 << 28 | 0xF << 16)) | clock << 16);
    kprintln!("intel: HDMI sound to \"{}\" ({} bytes of ELD, port {})", m.name, eld.len(), m.port);
}

/// The lit monitor, if it takes sound over HDMI: its name, whether it has speakers, and the
/// pin of the chipset's HDMI codec for its port (B 5, C 6, D 7).
pub fn audio_monitor() -> Option<(String, bool, u32)> {
    if !GPU.lock().as_ref().is_some_and(|g| matches!(g.gen, Gen::Snb | Gen::Ivb)) {
        return None;
    }
    let lit = LIT.lock();
    let l = lit.as_ref()?;
    let (_, speakers) = l.monitor.eld.as_ref()?;
    Some((l.name.clone(), *speakers, 4 + (l.port as u32 - 'A' as u32)))
}

// ---- a second monitor on Skylake to Comet Lake (gen 9: DDI ports) -------------------------------
//
// As i915 enables an HDMI output on these (hsw_crtc_enable with skl_ddi_pll_enable and
// intel_ddi_pre_enable_hdmi): power well 2 and the port's I/O power, a free display PLL (DPLL1-3)
// set for HDMI from the pixel clock (the WRPLL dividers), the port's clock from it, the port's
// HDMI voltage swing, transcoder B's timings and its DDI function (the port, HDMI or DVI), its
// clock from the port, the pipe on, the port's buffer on, and plane 1 of pipe B pointed at the
// picture. The display FIFO (896 blocks of DDB) is split between the pipes: pipe A keeps the
// first half (its watermarks trimmed to fit), pipe B gets the second. Only monitors that answer
// over GMBUS (HDMI, DVI, a DisplayPort socket with a passive HDMI adapter) are lit; DisplayPort
// monitors would need link training over AUX first.

/// Monitors on the DDI ports the firmware left dark (SFUSE_STRAP says which ports the board
/// has), asked for their EDID on the ports' GMBUS pins.
fn skl_find(g: &Gpu, log: bool) -> Vec<Monitor> {
    let strap = r(g, 0xC2014);
    let mut found = Vec::new();
    let mut have = Vec::new();
    for (port, bit, pin) in [('B', 2u32, 5u32), ('C', 1, 4), ('D', 0, 6)] {
        let n = port as u32 - 'A' as u32;
        if strap & (1 << bit) == 0 || r(g, 0x64000 + n * 0x100) & (1 << 31) != 0 {
            continue;
        }
        have.push(format!("DDI {}", port));
        if let Some(e) = gmbus_edid(g, pin) {
            let name = edid_name(&e).unwrap_or_else(|| format!("The monitor on port {}", port));
            let eld = crate::nvidia::audio::eld_from_edid(&e);
            if let Some(mode) = monitor_mode(&e, 300_000, None) {
                found.push(Monitor { name, port, mode, eld, edid: e.clone(), max_khz: 300_000 });
            }
        }
    }
    if log {
        kprintln!("intel: dark DDI ports {} (strap {:#010x}); plugged-in status {:#x}", if have.is_empty() { String::from("none") } else { have.join(", ") }, strap, plugged_bits(g));
        for m in &found {
            kprintln!("intel: second monitor \"{}\" on port {}: {}x{} at {} Hz ({} MHz)", m.name, m.port, m.mode.hact, m.mode.vact, m.mode.hz(), m.mode.clock_khz / 1000);
        }
    }
    found
}

/// The WRPLL settings for an HDMI pixel clock (i915's skl_ddi_hdmi_pll_dividers): DCO
/// integer and fraction, and CFGCR2's dividers and centre frequency.
fn skl_wrpll(clock_khz: u32) -> Option<(u32, u32, u32)> {
    const EVEN: [u64; 36] = [4, 6, 8, 10, 12, 14, 16, 18, 20, 24, 28, 30, 32, 36, 40, 42, 44, 48, 52, 54, 56, 60, 64, 66, 68, 70, 72, 76, 78, 80, 84, 88, 90, 92, 96, 98];
    const ODD: [u64; 7] = [3, 5, 7, 9, 15, 21, 35];
    const CENTRAL: [u64; 3] = [8_400_000_000, 9_000_000_000, 9_600_000_000];
    let afe = clock_khz as u64 * 1000 * 5;
    let mut best: Option<(u64, u64, u64)> = None; // (deviation, central, divider)
    for list in [&EVEN[..], &ODD[..]] {
        for &c in &CENTRAL {
            for &p in list {
                let dco = afe * p;
                let dev = if dco >= c { (dco - c) * 10_000 / c } else { (c - dco) * 10_000 / c };
                let ok = if dco >= c { dev < 100 } else { dev < 600 };
                if ok && best.is_none_or(|b| dev < b.0) {
                    best = Some((dev, c, p));
                }
            }
        }
        if best.is_some() {
            break; // even dividers first
        }
    }
    let (_, central, p) = best?;
    let (p0, p1, p2) = if p % 2 == 0 {
        let half = p / 2;
        match half {
            1 | 2 | 3 | 5 => (2, 1, half),
            _ if half % 2 == 0 => (2, half / 2, 2),
            _ if half % 3 == 0 => (3, half / 3, 2),
            _ if half % 7 == 0 => (7, half / 7, 2),
            _ => return None,
        }
    } else {
        match p {
            3 | 9 => (3, 1, p / 3),
            5 | 7 => (p, 1, 1),
            15 => (3, 1, 5),
            21 => (7, 1, 3),
            35 => (7, 1, 5),
            _ => return None,
        }
    };
    let cf = match central {
        9_600_000_000 => 0,
        9_000_000_000 => 1,
        _ => 3,
    };
    let pdiv = match p0 {
        1 => 0,
        2 => 1,
        3 => 2,
        _ => 4,
    };
    let kdiv = match p2 {
        5 => 0,
        2 => 1,
        3 => 2,
        _ => 3,
    };
    let qmode = (p1 != 1) as u64;
    let dco = p0 * p1 * p2 * afe; // Hz
    let integer = dco / 24_000_000;
    let fraction = ((dco / 24_000 - integer * 1_000_000) * 0x8000) / 1_000_000;
    let cfgcr1 = 1 << 31 | (fraction as u32) << 9 | integer as u32;
    let cfgcr2 = (p1 as u32) << 8 | (qmode as u32) << 7 | kdiv << 5 | pdiv << 2 | cf;
    Some((cfgcr1, cfgcr2, p as u32))
}

// ---- Haswell and Broadwell: a second monitor on a DDI port (HDMI or DVI) -----------------
//
// The ports are Skylake's (DDI B, C, D), the pipe, transcoder and plane registers are Ivy
// Bridge's, and the clock is this generation's own: one of two "WRPLLs", fed from the
// 2700 MHz LCPLL that already runs the laptop's panel. Following i915 (v6.6):
// hsw_power_well_enable, hsw_ddi_calculate_wrpll and hsw_ddi_wrpll_enable,
// hsw_ddi_enable_clock, hsw_prepare_hdmi_ddi_buffers, intel_ddi_enable_transcoder_clock,
// intel_ddi_enable_transcoder_func, intel_enable_transcoder, intel_enable_ddi_hdmi.

/// How far off (parts per million) i915 lets the WRPLL be for each pixel clock before it
/// stops looking for a setting that's kinder to the PLL (hsw_wrpll_get_budget_for_freq).
fn hsw_wrpll_budget(clock_hz: u64) -> u64 {
    match clock_hz {
        25_175_000 | 25_200_000 | 27_000_000 | 27_027_000 | 37_762_500 | 37_800_000 | 40_500_000 | 40_541_000 | 54_000_000 | 54_054_000 | 59_341_000 | 59_400_000 | 72_000_000 | 74_176_000 | 74_250_000
        | 81_000_000 | 81_081_000 | 89_012_000 | 89_100_000 | 108_000_000 | 108_108_000 | 111_264_000 | 111_375_000 | 148_352_000 | 148_500_000 | 162_000_000 | 162_162_000 | 222_525_000 | 222_750_000
        | 296_703_000 | 297_000_000 => 0,
        233_500_000 | 245_250_000 | 247_750_000 | 253_250_000 | 298_000_000 => 1500,
        169_128_000 | 169_500_000 | 179_500_000 | 202_000_000 => 2000,
        256_250_000 | 262_500_000 | 270_000_000 | 272_500_000 | 273_750_000 | 280_750_000 | 281_250_000 | 286_000_000 | 291_750_000 => 4000,
        267_250_000 | 268_500_000 => 5000,
        _ => 1000,
    }
}

/// The WRPLL's dividers for a pixel clock: (reference divider x2, feedback x2, post), which
/// give 540 MHz x n2 / (p x r2) (i915's hsw_ddi_calculate_wrpll and hsw_wrpll_update_rnp).
pub fn hsw_wrpll(clock_khz: u32) -> (u32, u32, u32) {
    const LC_FREQ: u64 = 2700;
    const LC_FREQ_2K: u64 = LC_FREQ * 2000;
    let clock = clock_khz as u64 * 1000;
    let freq2k = clock / 100;
    let budget = hsw_wrpll_budget(clock);
    if freq2k == 5_400_000 {
        return (2, 2, 1);
    }
    // (p, n2, r2); p = 0: none yet.
    let mut best = (0u64, 0u64, 0u64);
    for r2 in LC_FREQ * 2 / 400 + 1..=LC_FREQ * 2 / 48 {
        for n2 in 2400 * r2 / LC_FREQ + 1..=4800 * r2 / LC_FREQ {
            for p in (2..=64u64).step_by(2) {
                if best.0 == 0 {
                    best = (p, n2, r2);
                    continue;
                }
                let a = freq2k * budget * p * r2;
                let b = freq2k * budget * best.0 * best.2;
                let diff = (freq2k * p * r2).abs_diff(LC_FREQ_2K * n2);
                let diff_best = (freq2k * best.0 * best.2).abs_diff(LC_FREQ_2K * best.1);
                let (c, d) = (1_000_000 * diff, 1_000_000 * diff_best);
                if a < c && b < d {
                    // Both outside the budget: the closer one.
                    if best.0 * best.2 * diff < p * r2 * diff_best {
                        best = (p, n2, r2);
                    }
                } else if a >= c && b < d {
                    best = (p, n2, r2);
                } else if a >= c && b >= d {
                    // Both inside: the higher n2 / r2 squared (a faster reference and VCO).
                    if n2 * best.2 * best.2 > best.1 * r2 * r2 {
                        best = (p, n2, r2);
                    }
                }
            }
        }
    }
    (best.2 as u32, best.1 as u32, best.0 as u32)
}

#[derive(Default, Clone)]
struct HswSteps {
    lp_wm: Option<[u32; 3]>,
    wrpll: Option<u32>,
    clock: Option<u32>,
    trans: bool,
    pipe: bool,
    port: Option<u32>,
    plane: bool,
}

fn hsw_undo(g: &Gpu, st: &HswSteps) {
    if st.plane {
        w(g, 0x71180, 0);
        w(g, 0x7119C, 0);
    }
    if let Some(n) = st.port {
        w(g, 0x64000 + n * 0x100, r(g, 0x64000 + n * 0x100) & !(1 << 31));
    }
    if st.pipe {
        w(g, 0x71008, r(g, 0x71008) & !(1 << 31));
        wait_for(g, 0x71008, 1 << 30, 0, 50);
    }
    if st.trans {
        w(g, 0x61400, 0);
        w(g, 0x46144, 0);
    }
    if let Some(n) = st.clock {
        w(g, 0x46100 + n * 4, 7 << 29); // the port's clock: none
    }
    if let Some(ctl) = st.wrpll {
        w(g, ctl, r(g, ctl) & !(1 << 31));
    }
    if let Some(lp) = st.lp_wm {
        for (reg, v) in [0x45108u32, 0x4510C, 0x45110].into_iter().zip(lp) {
            w(g, reg, v);
        }
    }
    kprintln!("intel: pipe B switched off again");
}

fn hsw_light(g: &Gpu, m: &Monitor, st: &mut HswSteps, pic: &Picture) -> Result<(), String> {
    let md = m.mode;
    let n = m.port as u32 - 'A' as u32; // DDI B = 1
    kprintln!("intel: lighting \"{}\" on DDI {} (DVI mode): {} MHz, h {} {} {} {}, v {} {} {} {}", m.name, m.port, md.clock_khz / 1000, md.hact, md.hss, md.hse, md.htot, md.vact, md.vss, md.vse, md.vtot);
    // The display power well: pipes B and C and their transcoders live in it. Request it
    // (bit 31 of the driver's register) and wait for its state (bit 30); then, as i915
    // does after it comes on, write the VGA output register back to itself.
    if r(g, 0x45404) & (1 << 30) == 0 {
        w(g, 0x45404, r(g, 0x45404) | 1 << 31);
        if !wait_for(g, 0x45404, 1 << 30, 1 << 30, 20) {
            return Err(format!("the display power well didn't come on ({:#010x})", r(g, 0x45404)));
        }
        #[cfg(target_arch = "x86_64")]
        unsafe {
            let v: u8;
            core::arch::asm!("in al, dx", out("al") v, in("dx") 0x3CCu16, options(nomem, nostack, preserves_flags));
            core::arch::asm!("out dx, al", in("dx") 0x3C2u16, in("al") v, options(nomem, nostack, preserves_flags));
        }
    }
    if r(g, 0x71008) & (1 << 31) != 0 || r(g, 0x61400) & (1 << 31) != 0 {
        return Err(String::from("pipe B is already in use"));
    }
    if r(g, 0x130040) & (1 << 31) != 0 {
        return Err(String::from("the LCPLL (the clock everything is made from) is off"));
    }
    // A WRPLL nobody uses: not switched on, and no port's clock taken from it.
    let free = |id: u32| r(g, 0x46040 + id * 0x20) & (1 << 31) == 0 && (0..5u32).all(|p| r(g, 0x46100 + p * 4) >> 29 != 4 + id);
    let id = (0..2u32).find(|&i| free(i)).ok_or("both WRPLLs are in use")?;
    let ctl = 0x46040 + id * 0x20;
    let (r2, n2, p) = hsw_wrpll(md.clock_khz);
    if p == 0 || r2 == 0 {
        return Err(format!("no WRPLL setting for {} kHz", md.clock_khz));
    }
    let made = 540_000u64 * n2 as u64 / (p as u64 * r2 as u64);
    kprintln!("intel: WRPLL{}: r2 {}, n2 {}, p {} ({} kHz for {} kHz)", id + 1, r2, n2, p, made, md.clock_khz);
    // On, fed from the LCPLL, with its dividers; it needs 20 microseconds.
    w(g, ctl, 1 << 31 | 3 << 28 | n2 << 16 | p << 8 | r2);
    let _ = r(g, ctl);
    st.wrpll = Some(ctl);
    wait_us(100);
    // The port's clock from it.
    w(g, 0x46100 + n * 4, (4 + id) << 29);
    st.clock = Some(n);
    // HDMI's signal level, in the port's entry 9: this generation's usual (800 mV, no
    // emphasis: i915's hdmi_default_entry).
    let level = if g.gen == Gen::Hsw { (0x00FF_FFFFu32, 0x0004_0006u32) } else { (0x00FF_FFFF, 0x0014_0006) };
    let trans = 0x64E00 + n * 0x60 + 9 * 8;
    w(g, trans, level.0);
    w(g, trans + 4, level.1);
    // Transcoder B: its clock from the port, timings, source size, its DDI function.
    w(g, 0x46144, (n + 1) << 29);
    let tim = [
        (md.hact - 1) | (md.htot - 1) << 16,
        (md.hact - 1) | (md.htot - 1) << 16,
        (md.hss - 1) | (md.hse - 1) << 16,
        (md.vact - 1) | (md.vtot - 1) << 16,
        (md.vact - 1) | (md.vtot - 1) << 16,
        (md.vss - 1) | (md.vse - 1) << 16,
    ];
    for (k, v) in tim.iter().enumerate() {
        w(g, 0x61000 + k as u32 * 4, *v);
    }
    w(g, 0x61028, 0);
    w(g, 0x6101C, (md.hact - 1) << 16 | (md.vact - 1));
    if g.gen == Gen::Bdw {
        w(g, 0x71030, 0); // PIPEMISC: 8 bits, no dithering
    }
    let sync = if md.vpos { 1 << 17 } else { 0 } | if md.hpos { 1 << 16 } else { 0 };
    // DVI mode (plain TMDS: no infoframes or sound yet), 8 bits a colour.
    w(g, 0x61400, 1 << 31 | n << 28 | 1 << 24 | sync);
    st.trans = true;
    // Watermarks, as on Ivy Bridge: the low-power ones only suit one pipe, so off; pipe
    // B's plane fetches at a level worked out from the clock. And how long a line takes
    // (in eighths of a microsecond), which the hardware wants per pipe from here on.
    let lp = [r(g, 0x45108), r(g, 0x4510C), r(g, 0x45110)];
    st.lp_wm = Some(lp);
    for reg in [0x45110u32, 0x4510C, 0x45108] {
        w(g, reg, r(g, reg) & !(1 << 31));
    }
    let plane_wm = ((md.clock_khz as u64 * 4 * 20).div_ceil(64 * 10_000) as u32 + 2).clamp(8, 127);
    w(g, 0x45104, plane_wm << 16 | 8);
    w(g, 0x45274, ((md.htot as u64 * 8000 + md.clock_khz as u64 / 2) / md.clock_khz as u64).min(0x1FF) as u32);
    // The pipe on.
    w(g, 0x71008, 1 << 31);
    st.pipe = true;
    if !wait_for(g, 0x71008, 1 << 30, 1 << 30, 50) {
        return Err(String::from("pipe B didn't start"));
    }
    // The port's buffer on (keeping the board's "lanes reversed" setting, bit 16).
    w(g, 0x64000 + n * 0x100, (r(g, 0x64000 + n * 0x100) & (1 << 16)) | 1 << 31);
    st.port = Some(n);
    wait_us(1000);
    // Pipe B's plane: 32-bit X8R8G8B8, linear, no gamma table, its memory last (that arms it).
    w(g, 0x71180, 1 << 31 | 6 << 26);
    w(g, 0x71188, pic.pitch);
    w(g, 0x711A4, 0);
    w(g, 0x7119C, pic.gtt_off);
    st.plane = true;
    // Running? The frame counter must move.
    let before = r(g, 0x71040);
    wait_us(80_000);
    let after = r(g, 0x71040);
    kprintln!("intel: pipe B frame counter {} -> {}; DDI {} buffer {:#010x}, transcoder function {:#010x}, WRPLL {:#010x}, power well {:#010x}", before, after, m.port, r(g, 0x64000 + n * 0x100), r(g, 0x61400), r(g, ctl), r(g, 0x45404));
    if after == before {
        return Err(String::from("pipe B's frame counter doesn't move"));
    }
    Ok(())
}

#[derive(Default, Clone)]
struct SklSteps {
    power: bool,
    dpll: Option<u32>,
    clock: Option<u32>,
    trans: bool,
    pipe: bool,
    port: Option<u32>,
    plane: bool,
    ddb_a: Option<(u32, Vec<(u32, u32)>)>,
}

fn skl_undo(g: &Gpu, st: &SklSteps) {
    if st.plane {
        w(g, 0x71180, 0);
        w(g, 0x7119C, 0);
    }
    if let Some(n) = st.port {
        w(g, 0x64000 + n * 0x100, r(g, 0x64000 + n * 0x100) & !(1 << 31));
    }
    if st.pipe {
        w(g, 0x71008, r(g, 0x71008) & !(1 << 31));
        wait_for(g, 0x71008, 1 << 30, 0, 50);
    }
    if st.trans {
        w(g, 0x61400, 0);
        w(g, 0x46144, 0);
    }
    if let Some(n) = st.clock {
        w(g, 0x6C05C, r(g, 0x6C05C) | 1 << (n + 15));
    }
    if let Some(id) = st.dpll {
        let ctl = [0, 0x46014, 0x46040, 0x46060][id as usize];
        w(g, ctl, r(g, ctl) & !(1 << 31));
    }
    // Pipe A's share of the FIFO and its watermarks as they were (armed by its surface).
    if let Some((buf, wms)) = &st.ddb_a {
        for &(reg, v) in wms {
            w(g, reg, v);
        }
        w(g, 0x7027C, *buf);
        w(g, 0x7019C, r(g, 0x7019C));
    }
    let _ = st.power;
    kprintln!("intel: pipe B switched off again");
}

fn skl_light(g: &Gpu, m: &Monitor, st: &mut SklSteps, pic: &Picture) -> Result<(), String> {
    let md = m.mode;
    let n = m.port as u32 - 'A' as u32; // DDI B = 1
    let audio = m.eld.is_some();
    kprintln!("intel: lighting \"{}\" on DDI {} (DVI mode{}): {} MHz, h {} {} {} {}, v {} {} {} {}", m.name, m.port, if audio { ", no sound yet" } else { "" }, md.clock_khz / 1000, md.hact, md.hss, md.hse, md.htot, md.vact, md.vss, md.vse, md.vtot);
    if r(g, 0x71008) & (1 << 31) != 0 || r(g, 0x61400) & (1 << 31) != 0 {
        return Err(String::from("pipe B is already in use"));
    }
    // Power well 2 and the port's I/O power (driver's request register).
    let req = 1u32 << 31 | 1 << (2 * n + 3);
    w(g, 0x45404, r(g, 0x45404) | req);
    st.power = true;
    if !wait_for(g, 0x45404, req >> 1, req >> 1, 20) {
        return Err(format!("power well 2 or port {}'s power didn't come on ({:#010x})", m.port, r(g, 0x45404)));
    }
    // A free DPLL (1-3: DPLL0 makes the core clock and the panel's link).
    let ctls = [0u32, 0x46014, 0x46040, 0x46060];
    let ctrl2 = r(g, 0x6C05C);
    let used = |id: u32| r(g, ctls[id as usize]) & (1 << 31) != 0 || (0..5).any(|p| ctrl2 & (1 << (p + 15)) == 0 && ctrl2 & (1 << (p * 3)) != 0 && (ctrl2 >> (p * 3 + 1)) & 3 == id);
    let id = (1..4u32).find(|&i| !used(i)).ok_or("every display PLL is in use")?;
    let (cfgcr1, cfgcr2, p) = skl_wrpll(md.clock_khz).ok_or_else(|| format!("no PLL setting for {} kHz", md.clock_khz))?;
    kprintln!("intel: DPLL{}: CFGCR1 {:#010x}, CFGCR2 {:#06x} (divider {})", id, cfgcr1, cfgcr2, p);
    let c1 = r(g, 0x6C058) & !(0x3F << (id * 6));
    w(g, 0x6C058, c1 | (1 | 1 << 5) << (id * 6)); // override, HDMI mode
    let _ = r(g, 0x6C058);
    let cfg = 0x6C040 + (id - 1) * 8;
    w(g, cfg, cfgcr1);
    w(g, cfg + 4, cfgcr2);
    let _ = r(g, cfg + 4);
    w(g, ctls[id as usize], r(g, ctls[id as usize]) | 1 << 31);
    st.dpll = Some(id);
    if !wait_for(g, 0x6C060, 1 << (id * 8), 1 << (id * 8), 5) {
        return Err(format!("DPLL{} didn't lock", id));
    }
    // The port's clock from it.
    let v = r(g, 0x6C05C) & !(1 << (n + 15) | 3 << (n * 3 + 1));
    w(g, 0x6C05C, v | id << (n * 3 + 1) | 1 << (n * 3));
    st.clock = Some(n);
    // HDMI's voltage swing (Skylake's default level) in the port's entry 9.
    let trans = 0x64E00 + n * 0x60 + 9 * 8;
    w(g, trans, 0x8000_3015);
    w(g, trans + 4, 0xCD);
    // Transcoder B: timings, source size, 8 bits a colour, its DDI function and clock.
    let tim = [
        (md.hact - 1) | (md.htot - 1) << 16,
        (md.hact - 1) | (md.htot - 1) << 16,
        (md.hss - 1) | (md.hse - 1) << 16,
        (md.vact - 1) | (md.vtot - 1) << 16,
        (md.vact - 1) | (md.vtot - 1) << 16,
        (md.vss - 1) | (md.vse - 1) << 16,
    ];
    for (k, v) in tim.iter().enumerate() {
        w(g, 0x61000 + k as u32 * 4, *v);
    }
    w(g, 0x61028, 0);
    w(g, 0x6101C, (md.hact - 1) << 16 | (md.vact - 1));
    w(g, 0x71030, 0); // PIPEMISC: 8 bits, no dithering
    w(g, 0x46144, (n + 1) << 29); // TRANS_CLK_SEL: the port's clock
    let sync = if md.vpos { 1 << 17 } else { 0 } | if md.hpos { 1 << 16 } else { 0 };
    // DVI mode: HDMI's infoframes and sound aren't sent on these yet (so plain TMDS).
    let mode = 1;
    let _ = audio;
    w(g, 0x61400, 1 << 31 | n << 28 | mode << 24 | sync);
    st.trans = true;
    // The display FIFO: pipe A keeps the first half, pipe B gets the second. Pipe A's
    // watermarks above level 0 off, level 0 trimmed to fit; armed by rewriting its surface.
    const DDB: u32 = 896;
    let half = DDB / 2;
    let buf_a = r(g, 0x7027C);
    let mut wms = Vec::new();
    for lvl in 0..8u32 {
        let reg = 0x70240 + lvl * 4;
        wms.push((reg, r(g, reg)));
        let v = r(g, reg);
        let nv = if lvl == 0 { (v & !0x3FF) | (v & 0x3FF).min(half - 9) } else { v & !(1 << 31) };
        w(g, reg, nv);
    }
    wms.push((0x70268, r(g, 0x70268)));
    w(g, 0x70268, r(g, 0x70268) & !(1 << 31));
    st.ddb_a = Some((buf_a, wms));
    w(g, 0x7027C, (half - 9) << 16); // plane 1 of pipe A: blocks 0 .. half-9
    w(g, 0x7017C, (half - 1) << 16 | (half - 8)); // its cursor: 8 blocks
    w(g, 0x7019C, r(g, 0x7019C)); // arm pipe A's plane
    wait_us(20_000);
    // Pipe B's plane: its blocks and a level 0 watermark.
    w(g, 0x7127C, (DDB - 9) << 16 | half);
    w(g, 0x7117C, (DDB - 1) << 16 | (DDB - 8));
    w(g, 0x71240, 1 << 31 | 2 << 14 | 64);
    for lvl in 1..8u32 {
        w(g, 0x71240 + lvl * 4, 0);
    }
    w(g, 0x71268, 0);
    // The pipe on.
    w(g, 0x71008, 1 << 31);
    st.pipe = true;
    if !wait_for(g, 0x71008, 1 << 30, 1 << 30, 50) {
        return Err(String::from("pipe B didn't start"));
    }
    // The port's buffer on.
    w(g, 0x64000 + n * 0x100, 1 << 31);
    st.port = Some(n);
    wait_us(1000);
    // Plane 1 of pipe B: X8R8G8B8, linear, stride in 64-byte units, its surface last.
    w(g, 0x71180, 1 << 31 | 4 << 24 | 1 << 13); // (pipe and plane gamma off: colours as they are)
    w(g, 0x71188, pic.pitch / 64);
    w(g, 0x7118C, 0);
    w(g, 0x71190, (md.vact - 1) << 16 | (md.hact - 1));
    w(g, 0x711A4, 0);
    w(g, 0x7119C, pic.gtt_off);
    st.plane = true;
    // Running? The frame counter, and underruns (DE pipe B interrupts, bit 31).
    w(g, 0x44418, 1 << 31);
    let before = r(g, 0x71040);
    wait_us(80_000);
    let after = r(g, 0x71040);
    kprintln!("intel: pipe B frame counter {} -> {}; DDI {} buffer {:#010x}, transcoder function {:#010x}, underrun {}", before, after, m.port, r(g, 0x64000 + n * 0x100), r(g, 0x61400), r(g, 0x44418) & (1 << 31) != 0);
    if after == before {
        return Err(String::from("pipe B's frame counter doesn't move"));
    }
    Ok(())
}

// ---- Night light by the display engine's colour tables ----------------------------------------

/// The pipes whose colour tables carry the night light, and how their planes were set before
/// (the plane's own gamma switch).
static NIGHT: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

/// Night light done by the display engine (Sandy Bridge to Broadwell): each lit pipe's
/// 256-entry colour table set to the gains (of 256) and its plane told to use it, so nothing
/// is spent on each pixel sent. Only when every screen is this chip's (the firmware's picture
/// in its aperture, `main_phys`; no second screen on another chip) and each lit pipe's table
/// is in its ordinary 8-bit mode; and the tables read back as written. True if the engine does
/// it (else everything is as it was, and Solon warms the pixels itself). All 256s puts the
/// tables and planes back.
pub fn set_night(gains: [u32; 3], main_phys: u64, other_second: bool) -> bool {
    let guard = GPU.lock();
    let Some(g) = guard.as_ref() else { return false };
    let mut night = NIGHT.lock();
    let pipes = match g.gen {
        Gen::Snb => 2,
        Gen::Ivb | Gen::Hsw | Gen::Bdw => 3,
        _ => return false,
    };
    let undo = |g: &Gpu, night: &mut Vec<(u32, u32)>| {
        for &(p, cntr) in night.iter() {
            for i in 0..256u32 {
                w(g, 0x4A000 + p * 0x800 + i * 4, i << 16 | i << 8 | i);
            }
            w(g, 0x70180 + p * 0x1000, cntr);
            let surf = r(g, 0x7019C + p * 0x1000);
            w(g, 0x7019C + p * 0x1000, surf);
        }
        night.clear();
    };
    let ours = g.aperture.is_some_and(|(ap, size)| main_phys >= ap && main_phys < ap + size);
    if gains == [256; 3] || !ours || other_second {
        undo(g, &mut night);
        return false;
    }
    // The lit pipes, each with its table in the ordinary mode.
    let mut lit = Vec::new();
    for p in 0..pipes {
        let (conf, cntr) = (r(g, 0x70008 + p * 0x1000), r(g, 0x70180 + p * 0x1000));
        if conf & 1 << 31 == 0 || cntr & 1 << 31 == 0 {
            continue;
        }
        let mode = if matches!(g.gen, Gen::Hsw | Gen::Bdw) { r(g, 0x4A480 + p * 0x800) & 3 } else { (conf >> 24) & 3 };
        if mode != 0 {
            kprintln!("intel: pipe {}'s colour table isn't in its ordinary mode ({}): the night light warms the pixels", (b'A' + p as u8) as char, mode);
            undo(g, &mut night);
            return false;
        }
        lit.push(p);
    }
    if lit.is_empty() {
        undo(g, &mut night);
        return false;
    }
    let first = night.is_empty();
    for &p in &lit {
        for i in 0..256u32 {
            let c = |k: usize| (i * gains[k].min(256) / 256).min(255);
            w(g, 0x4A000 + p * 0x800 + i * 4, c(0) << 16 | c(1) << 8 | c(2));
        }
        if !night.iter().any(|n| n.0 == p) {
            let cntr = r(g, 0x70180 + p * 0x1000);
            night.push((p, cntr));
            // The plane through the table (bit 30), armed by writing its surface again.
            w(g, 0x70180 + p * 0x1000, cntr | 1 << 30);
            let surf = r(g, 0x7019C + p * 0x1000);
            w(g, 0x7019C + p * 0x1000, surf);
        }
    }
    // Read back: the brightest entry as written, the plane through the table.
    let want = |k: usize| (255 * gains[k].min(256) / 256).min(255);
    let ok = lit.iter().all(|&p| r(g, 0x4A000 + p * 0x800 + 255 * 4) & 0xFF_FFFF == want(0) << 16 | want(1) << 8 | want(2) && r(g, 0x70180 + p * 0x1000) & 1 << 30 != 0);
    if !ok {
        kprintln!("intel: the colour tables didn't read back as written: the night light warms the pixels");
        undo(g, &mut night);
        return false;
    }
    if first {
        kprintln!("intel: the night light by the display engine's colour tables (pipes {:?})", lit.iter().map(|&p| (b'A' + p as u8) as char).collect::<Vec<_>>());
    }
    true
}


// ---- the pointer by the display engine's pointer plane ----------------------------------------

/// The pointer's picture in graphics memory (256 by 256, 32-bit with opacity), where it is in
/// the graphics translation table, and the processor's write-combined view of it; which pipe
/// shows each screen (0 the firmware's, 1 the second Solon lit), its hot spot.
struct HwCursor {
    mem: crate::memory::Dma,
    gtt_off: u32,
    virt: u64,
    pipes: [Option<u32>; 2],
    hot: (i32, i32),
}

static CURSOR: Mutex<Option<HwCursor>> = Mutex::new(None);
/// The pointer plane was tried and didn't work (or isn't allowed: boot option
/// "cursor=software"): not again.
static CURSOR_OFF: AtomicU32 = AtomicU32::new(0);
/// Where the firmware's picture is (physical), to find the pipe that shows it.
static MAIN_FB: Mutex<u64> = Mutex::new(0);

/// Boot option "cursor=software": the pointer drawn in the picture, never by the plane.
pub fn cursor_software_only() {
    CURSOR_OFF.store(1, Relaxed);
}

pub fn set_main_fb(phys: u64) {
    *MAIN_FB.lock() = phys;
}

/// A pipe's pointer registers (Sandy Bridge: pipe B's 0x40 on; later, each pipe 0x1000 on):
/// control, base, position, and the base it's showing now ("live").
fn cur_reg(g: &Gpu, pipe: u32, off: u32) -> u32 {
    if g.gen == Gen::Snb { 0x70080 + pipe * 0x40 + off } else { 0x70080 + pipe * 0x1000 + off }
}
const CUR_CNTR: u32 = 0;
const CUR_BASE: u32 = 4;
const CUR_POS: u32 = 8;
const CUR_LIVE: u32 = 0x2C;
/// 256 by 256, 32 bits with opacity, through the pipe's colour table (as i915 sets it).
const CUR_MODE: u32 = 0x23 | 1 << 26;

/// Pages of memory in the graphics translation table from `gtt_off` on (uncached: the
/// display engine doesn't look in the processor's caches).
fn map_pages(g: &Gpu, phys: u64, gtt_off: u32, pages: usize) {
    let first = gtt_off as u64 / 4096;
    if g.gen.gtt64() {
        let gtt = crate::memory::map_mmio(g.bar0.0 + g.bar0.1 / 2, (first + pages as u64) * 8 + 0x1000);
        for k in 0..pages as u64 {
            let pa = phys + k * 4096;
            unsafe { write_volatile((gtt + (first + k) * 8) as *mut u64, pa | 1 << 4 | 1 << 3 | 1 << 1 | 1) };
        }
        let _ = unsafe { read_volatile((gtt + (first + pages as u64 - 1) * 8) as *const u64) };
    } else {
        let gtt = crate::memory::map_mmio(g.bar0.0 + g.bar0.1 / 2, (first + pages as u64) * 4 + 0x1000);
        for k in 0..pages as u64 {
            let pa = phys + k * 4096;
            let pte = if g.gen == Gen::Hsw { (pa as u32 & 0xFFFF_F000) | ((pa >> 28) as u32 & 0x7F0) | 1 } else { (pa as u32 & 0xFFFF_F000) | ((pa >> 28) as u32 & 0xFF0) | 1 << 1 | 1 };
            unsafe { write_volatile((gtt + (first + k) * 4) as *mut u32, pte) };
        }
        let _ = unsafe { read_volatile((gtt + (first + pages as u64 - 1) * 4) as *const u32) };
    }
    w(g, 0x101008, 1); // GFX_FLSH_CNTL: the GPU forgets old translations
    let _ = r(g, 0x101008);
}

/// Whether screen `k`'s pointer can be the pipe's pointer plane (Sandy Bridge to Broadwell):
/// set up the first time (its picture's memory mapped for the engine, a fresh place in the
/// translation table after the firmware's picture), then tried: the plane switched on with
/// nothing to show, and only trusted if the engine says it's showing it within 50 ms.
pub fn cursor_ready(k: usize) -> bool {
    if CURSOR_OFF.load(Relaxed) != 0 || k > 1 {
        return false;
    }
    let guard = GPU.lock();
    let Some(g) = guard.as_ref() else { return false };
    if !matches!(g.gen, Gen::Snb | Gen::Ivb | Gen::Hsw | Gen::Bdw) {
        return false;
    }
    // Which pipe shows this screen: the firmware's picture's pipe (its plane's surface is
    // where the picture is in the aperture), or the second monitor Solon lit (pipe B).
    let pipe = if k == 0 {
        let main = *MAIN_FB.lock();
        let Some((ap, size)) = g.aperture else { return false };
        if main < ap || main >= ap + size {
            return false;
        }
        let off = (main - ap) as u32 & !0xFFF;
        let pipes = if g.gen == Gen::Snb { 2 } else { 3 };
        match (0..pipes).find(|&p| r(g, 0x70180 + p * 0x1000) & 1 << 31 != 0 && r(g, 0x7019C + p * 0x1000) & !0xFFF == off) {
            Some(p) => p,
            None => return false,
        }
    } else if LIT.lock().is_some() {
        1
    } else {
        return false;
    };
    let mut cur = CURSOR.lock();
    if cur.is_none() {
        let fw_pipe = g.panel.map_or(0, |p| p.pipe) * 0x1000;
        let fw_surf = r(g, 0x7019C + fw_pipe) & !0xFFF;
        let fw_size = r(g, 0x70188 + fw_pipe) as u64 * ((r(g, 0x6001C + fw_pipe) & 0xFFF) + 1) as u64;
        // (2 MiB after the firmware's picture: the second monitor's picture goes 8 MiB after.)
        let gtt_off = ((fw_surf as u64 + fw_size).next_multiple_of(0x10_0000) + 0x20_0000) as u32;
        let bytes = 256 * 256 * 4;
        let mem = crate::memory::Dma::new(bytes, 0x1_0000);
        flush_cache(mem.ptr::<u8>() as u64, bytes);
        map_pages(g, mem.phys(), gtt_off, bytes / 4096);
        let virt = match g.aperture {
            Some((ap, size)) if gtt_off as u64 + bytes as u64 <= size => crate::memory::map_wc(ap + gtt_off as u64, bytes as u64),
            _ => crate::memory::map_wc(mem.phys(), bytes as u64),
        };
        unsafe { core::ptr::write_bytes(virt as *mut u8, 0, bytes) };
        *cur = Some(HwCursor { mem, gtt_off, virt, pipes: [None, None], hot: (0, 0) });
    }
    let c = cur.as_mut().unwrap();
    if c.pipes[k] == Some(pipe) {
        return true;
    }
    // Tried: off the screen's corner, nothing drawn yet.
    w(g, cur_reg(g, pipe, CUR_POS), 1 << 31 | 300 << 16 | 1 << 15 | 300);
    w(g, cur_reg(g, pipe, CUR_CNTR), CUR_MODE);
    w(g, cur_reg(g, pipe, CUR_BASE), c.gtt_off);
    let shown = wait_for(g, cur_reg(g, pipe, CUR_LIVE), 0xFFFF_F000, c.gtt_off & 0xFFFF_F000, 50);
    if !shown {
        w(g, cur_reg(g, pipe, CUR_CNTR), 0);
        w(g, cur_reg(g, pipe, CUR_BASE), 0);
        kprintln!("intel: pipe {}'s pointer plane didn't take its picture (live {:#x}, wanted {:#x}): the pointer is drawn", (b'A' + pipe as u8) as char, r(g, cur_reg(g, pipe, CUR_LIVE)), c.gtt_off);
        CURSOR_OFF.store(1, Relaxed);
        return false;
    }
    c.pipes[k] = Some(pipe);
    kprintln!("intel: the pointer on screen {} by pipe {}'s pointer plane (picture at GPU address {:#x})", k + 1, (b'A' + pipe as u8) as char, c.gtt_off);
    true
}

/// A new picture for the pointer plane (256 by 256, premultiplied) and its hot spot.
pub fn cursor_picture(img: &[u32], hx: usize, hy: usize) {
    let mut cur = CURSOR.lock();
    let Some(c) = cur.as_mut() else { return };
    let n = img.len().min(256 * 256);
    // SAFETY: the view is 256 * 256 * 4 bytes, write-combined.
    unsafe { core::ptr::copy_nonoverlapping(img.as_ptr(), c.virt as *mut u32, n) };
    crate::cpu::write_fence();
    c.hot = (hx as i32, hy as i32);
}

/// Screen `k`'s pointer at (x, y) (its tip, in the screen's pixels), or off.
pub fn cursor_at(k: usize, at: Option<(i32, i32)>) {
    let guard = GPU.lock();
    let Some(g) = guard.as_ref() else { return };
    let cur = CURSOR.lock();
    let Some(c) = cur.as_ref() else { return };
    let Some(pipe) = c.pipes.get(k).copied().flatten() else { return };
    match at {
        None => w(g, cur_reg(g, pipe, CUR_CNTR), 0),
        Some((x, y)) => {
            let (x, y) = (x - c.hot.0, y - c.hot.1);
            let pos = if y < 0 { 1 << 31 } else { 0 } | (y.unsigned_abs() & 0xFFF) << 16 | if x < 0 { 1 << 15 } else { 0 } | (x.unsigned_abs() & 0xFFF);
            w(g, cur_reg(g, pipe, CUR_POS), pos);
            // (Written each time: after deep sleep the plane's registers are gone.)
            w(g, cur_reg(g, pipe, CUR_CNTR), CUR_MODE);
        }
    }
    // Writing the base makes the others take effect.
    w(g, cur_reg(g, pipe, CUR_BASE), c.gtt_off);
}

/// After deep sleep: the pointer's picture back in the translation table.
fn cursor_after_sleep(g: &Gpu) {
    if let Some(c) = CURSOR.lock().as_ref() {
        map_pages(g, c.mem.phys(), c.gtt_off, 256 * 256 * 4 / 4096);
    }
}

// ---- video on the display engine's overlay plane ("sprite") ----------------------------------------
//
// Besides its main picture and the pointer, each pipe can show one more picture laid into the
// main one: the sprite plane. It takes video as it comes from a decoder (YUV 4:2:2, two
// bytes a pixel), converts it to RGB and enlarges it itself, as the picture is sent to the
// screen: the processor only copies the decoded frame into the plane's memory, instead of
// converting and scaling every pixel and then sending the result. Where it shows is decided
// pixel by pixel: wherever the main picture has one particular colour (the "key": a dark
// purple nothing else uses), the video shows through; everywhere else the desktop does. So
// the player paints its picture's rectangle in the key colour and draws its controls over
// it as ever, and menus and other windows cover the video like anything else.
//
// Ivy Bridge only so far (Sandy Bridge's plane has other registers; Haswell's can't enlarge).
// As i915's ivb_sprite code programs it: stride, position and size, the scaler with the source size,
// the key, the control word, then the surface address, which arms everything for the next
// refresh. Two frames of memory, shown in turn, so a frame is never seen half copied. The
// low-power watermarks are off while it scales (i915: they aren't valid with a scaled
// sprite on these chips) and the sprite's own watermark is set.

/// The key colour: the video shows where the desktop's picture is exactly this.
pub const OVERLAY_KEY: u32 = 0x0B_02_14;

struct Overlay {
    pipe: u32,
    /// Two frames (YUYV, `stride` bytes a row, `w` x `h`), where they are for the display
    /// engine and for the processor (write-combined).
    mem: [crate::memory::Dma; 2],
    gtt: [u32; 2],
    virt: [u64; 2],
    stride: u32,
    w: u32,
    h: u32,
    /// The frame being shown, or none yet.
    front: Option<usize>,
    /// Where on the screen (x, y, w, h), and the colours' kind (BT.709, full range).
    place: (u32, u32, u32, u32),
    colours: (bool, bool),
    on: bool,
    /// The low-power watermarks as they were (put back when the plane goes off), and the
    /// pipe's own.
    lp_wm: [u32; 3],
    wm0: u32,
}

static OVERLAY: Mutex<Option<Overlay>> = Mutex::new(None);
/// The overlay may be used right now (the desktop is shown as it is on this chip's one screen,
/// and nothing is recording it): the main loop says; and until when (ticks) it's held back
/// for a screenshot (the video is then drawn into the picture as before).
static OVERLAY_ALLOWED: AtomicU32 = AtomicU32::new(0);
static OVERLAY_HOLD: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
/// How its first picture went: 0 not tried yet, 1 the plane didn't take it (not tried again),
/// 2 it showed it.
static OVERLAY_TRIED: AtomicU32 = AtomicU32::new(0);

/// The main loop: whether the desktop is shown in a way the overlay fits (1:1 on the first
/// screen, no second screen, nothing recording the screen).
pub fn overlay_allow(yes: bool) {
    OVERLAY_ALLOWED.store(yes as u32, Relaxed);
}

/// Draw the video into the desktop's picture for the next few frames (a screenshot is being
/// taken of it).
pub fn overlay_hold() {
    OVERLAY_HOLD.store(crate::interrupts::TICKS.load(Relaxed) + 10, Relaxed);
}

/// A video player may use the overlay now.
pub fn overlay_ok() -> bool {
    OVERLAY_ALLOWED.load(Relaxed) != 0 && OVERLAY_TRIED.load(Relaxed) != 1 && crate::interrupts::TICKS.load(Relaxed) >= OVERLAY_HOLD.load(Relaxed) && GPU.lock().as_ref().is_some_and(|g| g.gen == Gen::Ivb)
}

/// The plane has shown a video (for Settings).
pub fn overlay_shown() -> bool {
    OVERLAY_TRIED.load(Relaxed) == 2
}

/// A decoded frame (planes with their strides, the visible part `w` x `h` from `crop`) into
/// the overlay's hidden frame, which is then shown from the next refresh, laid into the
/// screen at `place` (x, y, w, h). False if the overlay can't show this (too wide: its
/// scaler takes up to 2048 pixels a row; shrunk to less than half; no memory; the plane
/// didn't take it): the caller draws the video itself. The visible part is `pw` x `ph`.
#[allow(clippy::too_many_arguments)]
pub fn overlay_frame(y: &[u8], u: &[u8], v: &[u8], stride: usize, crop: (usize, usize), pw: usize, ph: usize, bt709: bool, full_range: bool, place: (u32, u32, u32, u32)) -> bool {
    if !overlay_ok() || pw < 8 || ph < 8 || pw > 2048 || ph > 2048 || place.2 < 8 || place.3 < 8 || place.2 as usize * 2 < pw || place.3 as usize * 2 < ph {
        return false;
    }
    let guard = GPU.lock();
    let Some(g) = guard.as_ref() else { return false };
    let mut ov = OVERLAY.lock();
    // The pipe that shows the firmware's picture (as for the pointer plane).
    let main = *MAIN_FB.lock();
    let Some((ap, size)) = g.aperture else { return false };
    if main < ap || main >= ap + size {
        return false;
    }
    let off = (main - ap) as u32 & !0xFFF;
    let Some(pipe) = (0..3).find(|&p| r(g, 0x70180 + p * 0x1000) & 1 << 31 != 0 && r(g, 0x7019C + p * 0x1000) & !0xFFF == off) else { return false };
    // (Whole pairs of pixels.)
    let pw = pw & !1;
    let (w32, h32) = (pw as u32, ph as u32);
    if ov.as_ref().is_none_or(|o| o.w != w32 || o.h != h32 || o.pipe != pipe) {
        if let Some(old) = ov.take() {
            overlay_stop(g, &old);
        }
        // Memory for two frames, after the pointer's picture and the second monitor's
        // pictures in the translation table (72 MiB after the firmware's picture).
        let stride = (w32 * 2).next_multiple_of(64);
        let bytes = (stride * h32) as usize;
        let pages = bytes.div_ceil(4096);
        let fw_pipe = g.panel.map_or(0, |p| p.pipe) * 0x1000;
        let fw_surf = r(g, 0x7019C + fw_pipe) & !0xFFF;
        let fw_size = r(g, 0x70188 + fw_pipe) as u64 * ((r(g, 0x6001C + fw_pipe) & 0xFFF) + 1) as u64;
        let base = ((fw_surf as u64 + fw_size).next_multiple_of(0x10_0000) + 0x480_0000) as u32;
        let make = |k: u32| {
            let mem = crate::memory::Dma::new(pages * 4096, 0x1_0000);
            let gtt_off = base + k * (pages as u32 * 4096).next_multiple_of(0x10_0000);
            flush_cache(mem.ptr::<u8>() as u64, pages * 4096);
            map_pages(g, mem.phys(), gtt_off, pages);
            let virt = crate::memory::map_wc(mem.phys(), bytes as u64);
            // (Black in YUYV: Y 16, U and V 128.)
            for i in 0..bytes / 4 {
                unsafe { write_volatile((virt as *mut u32).add(i), 0x8010_8010) };
            }
            (mem, gtt_off, virt)
        };
        let (a, b) = (make(0), make(1));
        crate::cpu::write_fence();
        *ov = Some(Overlay { pipe, mem: [a.0, b.0], gtt: [a.1, b.1], virt: [a.2, b.2], stride, w: w32, h: h32, front: None, place: (0, 0, 0, 0), colours: (false, false), on: false, lp_wm: [0; 3], wm0: 0 });
        kprintln!("intel: video overlay: frames of {}x{} at GPU addresses {:#x} and {:#x} on pipe {}", pw, ph, a.1, b.1, (b'A' + pipe as u8) as char);
    }
    let o = ov.as_mut().unwrap();
    // The frame into the one not shown: each pair of pixels as Y0 U Y1 V (the colour of
    // every second row of the 4:2:0 picture used twice).
    let back = o.front.map_or(0, |f| f ^ 1);
    let dst = o.virt[back] as *mut u8;
    let cs = stride / 2;
    let mut line = [0u32; 1024];
    for row in 0..ph {
        let yr = &y[(crop.1 + row) * stride + crop.0..][..pw];
        let (ur, vr) = (&u[((crop.1 + row) / 2) * cs + crop.0 / 2..][..pw / 2], &v[((crop.1 + row) / 2) * cs + crop.0 / 2..][..pw / 2]);
        // (A row put together in ordinary memory, then sent to the plane's in one go.)
        for (((q, yy), &uu), &vv) in line.iter_mut().zip(yr.chunks_exact(2)).zip(ur).zip(vr) {
            *q = yy[0] as u32 | (uu as u32) << 8 | (yy[1] as u32) << 16 | (vv as u32) << 24;
        }
        unsafe { core::ptr::copy_nonoverlapping(line.as_ptr(), dst.add(row * o.stride as usize) as *mut u32, pw / 2) };
    }
    crate::cpu::write_fence();
    o.front = Some(back);
    let first = !o.on;
    if first {
        // Watermarks: the low-power ones off while the plane scales; the pipe's sprite level
        // set like its main plane's (i915's first method).
        o.lp_wm = [r(g, 0x45108), r(g, 0x4510C), r(g, 0x45110)];
        o.wm0 = r(g, 0x45100 + pipe * 4);
        for reg in [0x45110u32, 0x4510C, 0x45108] {
            w(g, reg, r(g, reg) & !(1 << 31));
        }
        let plane = (o.wm0 >> 16) & 0x7F;
        w(g, 0x45100 + pipe * 4, (o.wm0 & !(0x7F << 8)) | plane.max(8) << 8);
        o.on = true;
    }
    overlay_arm(g, o, place, (bt709, full_range));
    if first {
        // Tried: the plane must say it shows the frame within 50 ms.
        let live = 0x702AC + pipe * 0x1000;
        if !wait_for(g, live, 0xFFFF_F000, o.gtt[back] & 0xFFFF_F000, 50) {
            kprintln!("intel: video overlay: the plane didn't take its picture (live {:#x}, wanted {:#x}): videos are drawn as before", r(g, live), o.gtt[back]);
            let old = ov.take().unwrap();
            overlay_stop(g, &old);
            OVERLAY_TRIED.store(1, Relaxed);
            return false;
        }
        OVERLAY_TRIED.store(2, Relaxed);
        kprintln!("intel: video on the overlay plane: {}x{} shown at {}x{} (control {:#x}, scaler {:#x})", pw, ph, place.2, place.3, r(g, 0x70280 + pipe * 0x1000), r(g, 0x70304 + pipe * 0x1000));
    }
    true
}

/// The plane's registers for the frame to show next, at `place`.
fn overlay_arm(g: &Gpu, o: &mut Overlay, place: (u32, u32, u32, u32), colours: (bool, bool)) {
    let p = o.pipe * 0x1000;
    let Some(front) = o.front else { return };
    o.place = place;
    o.colours = colours;
    w(g, 0x70288 + p, o.stride);
    w(g, 0x7028C + p, place.1 << 16 | place.0);
    w(g, 0x70290 + p, (place.3 - 1) << 16 | (place.2 - 1));
    w(g, 0x70304 + p, if place.2 != o.w || place.3 != o.h { 1 << 31 | (o.w - 1) << 16 | (o.h - 1) } else { 0 });
    // Shown where the main picture is the key colour (all 24 bits compared).
    w(g, 0x70294 + p, OVERLAY_KEY);
    w(g, 0x70298 + p, 0x00FF_FFFF);
    w(g, 0x702A0 + p, OVERLAY_KEY);
    if g.gen == Gen::Ivb {
        w(g, 0x70284 + p, 0);
    }
    w(g, 0x702A4 + p, 0);
    // On; YUV 4:2:2 as Y U Y V; its own gamma off; through the pipe's colour table if the
    // main plane is (the night light); the colours' kind; the key.
    let through_table = r(g, 0x70180 + p) & 1 << 30;
    let mut ctl = 1 << 31 | 1 << 13 | 1 << 2 | through_table;
    if g.gen == Gen::Ivb {
        ctl |= 1 << 14;
    }
    if colours.0 {
        ctl |= 1 << 18;
    }
    if colours.1 {
        ctl |= 1 << 28;
    }
    w(g, 0x70280 + p, ctl);
    w(g, 0x7029C + p, o.gtt[front]);
}

/// The overlay at another place on the screen (the player's window moved or changed size),
/// with the frame it shows.
#[allow(dead_code)] // (Videos runs separately now: Solon shows its picture itself)
pub fn overlay_place(place: (u32, u32, u32, u32)) {
    let guard = GPU.lock();
    let Some(g) = guard.as_ref() else { return };
    let mut ov = OVERLAY.lock();
    if let Some(o) = ov.as_mut().filter(|o| o.on && o.place != place) {
        if place.2 >= 8 && place.3 >= 8 && place.2 * 2 >= o.w && place.3 * 2 >= o.h {
            let colours = o.colours;
            overlay_arm(g, o, place, colours);
        }
    }
}

/// Whether a video is on the overlay now.
#[allow(dead_code)] // (Videos runs separately now: Solon shows its picture itself)
pub fn overlay_on() -> bool {
    OVERLAY.lock().as_ref().is_some_and(|o| o.on)
}

fn overlay_stop(g: &Gpu, o: &Overlay) {
    if !o.on {
        return;
    }
    let p = o.pipe * 0x1000;
    w(g, 0x70280 + p, 0);
    w(g, 0x70304 + p, 0);
    w(g, 0x7029C + p, 0);
    // (A refresh, so the plane has let go of its memory before that's given back.)
    wait_us(20_000);
    w(g, 0x45100 + o.pipe * 4, o.wm0);
    for (reg, v) in [0x45108u32, 0x4510C, 0x45110].into_iter().zip(o.lp_wm) {
        w(g, reg, v);
    }
}

/// The overlay off (the video stopped, its window closed or hidden, or the desktop is shown
/// another way now) and its memory given back.
pub fn overlay_off() {
    let guard = GPU.lock();
    let mut ov = OVERLAY.lock();
    if let (Some(g), Some(o)) = (guard.as_ref(), ov.take()) {
        overlay_stop(g, &o);
    }
}

/// After deep sleep: the overlay's frames back in the translation table (the next frame
/// switches the plane on again).
fn overlay_after_sleep(g: &Gpu) {
    if let Some(o) = OVERLAY.lock().as_ref() {
        for k in 0..2 {
            map_pages(g, o.mem[k].phys(), o.gtt[k], ((o.stride * o.h) as usize).div_ceil(4096));
        }
    }
}

// ---- the second monitor shown from two pictures in turn ------------------------------------------

/// The two pictures' places in the translation table (the first, then the second).
static FLIP_GTT: Mutex<[u32; 2]> = Mutex::new([0; 2]);

/// The second monitor Solon lit, shown from two pictures in turn (Sandy Bridge to Broadwell):
/// a second picture made beside the first; (the one to draw into, the one shown now), the
/// processor's views of them.
pub fn second_flip() -> Option<(u64, u64)> {
    let gl = GPU.lock();
    let g = gl.as_ref()?;
    if !matches!(g.gen, Gen::Snb | Gen::Ivb | Gen::Hsw | Gen::Bdw) {
        return None;
    }
    let mut lit = LIT.lock();
    let l = lit.as_mut()?;
    if l.flip.is_none() {
        let md = l.monitor.mode;
        match make_picture(g, &md, 1) {
            Ok(p) => l.flip = Some(p),
            Err(e) => {
                kprintln!("intel: no second picture for the second monitor ({}): one frame", e);
                return None;
            }
        }
    }
    let f = l.flip.as_ref()?;
    *FLIP_GTT.lock() = [l.pic.gtt_off, f.gtt_off];
    kprintln!("intel: the second monitor shown from two pictures in turn (GPU addresses {:#x} and {:#x})", l.pic.gtt_off, f.gtt_off);
    Some((f.virt, l.pic.virt))
}

/// Show picture `i` on the second monitor from its next refresh (pipe B's plane surface,
/// which the engine takes at the start of a frame).
pub fn flip_show(i: usize) -> bool {
    let gl = GPU.lock();
    let Some(g) = gl.as_ref() else { return false };
    w(g, 0x7119C, FLIP_GTT.lock()[i & 1]);
    true
}

/// Until picture `i` is what the second monitor shows (its "live" surface), up to 50 ms.
pub fn flip_wait(i: usize) -> bool {
    let gl = GPU.lock();
    let Some(g) = gl.as_ref() else { return false };
    let want = FLIP_GTT.lock()[i & 1] & 0xFFFF_F000;
    wait_for(g, 0x711AC, 0xFFFF_F000, want, 50)
}
