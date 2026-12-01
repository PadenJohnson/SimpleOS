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

/// 128 bytes of EDID from address 0x50 on a GMBUS pin.
fn gmbus_edid(g: &Gpu, pin: u32) -> Option<Vec<u8>> {
    let base = 0xC5100u32; // PCH GMBUS (all these generations)
    let (g0, g1, g2, g3) = (base, base + 4, base + 8, base + 0xC);
    w(g, g0, pin); // 100 kHz, this pin
    // Write the offset (0), then read 128 bytes; SW_RDY each step, as the manual says.
    w(g, g1, 1 << 31); // clear (SW_CLR_INT)
    w(g, g1, 0);
    w(g, g3, 0);
    w(g, g1, 1 << 30 | 1 << 25 | 1 << 16 | 0x50 << 1); // SW_RDY, cycle WAIT, 1 byte, write
    if !wait_for(g, g2, 1 << 11 | 1 << 10, 1 << 11, 20) {
        w(g, g1, 1 << 31);
        w(g, g1, 0);
        return None; // no answer (no monitor here)
    }
    w(g, g1, 1 << 30 | 1 << 27 | 1 << 25 | 128 << 16 | 0x50 << 1 | 1); // SW_RDY, STOP, WAIT, 128, read
    let mut out = Vec::with_capacity(128);
    while out.len() < 128 {
        if !wait_for(g, g2, 1 << 11 | 1 << 10, 1 << 11, 20) {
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
    (out.len() == 128 && out[0..8] == [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0]).then_some(out)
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
    let mut g = Gpu { mmio, gen, device: d.device, panel: None, saved: Vec::new() };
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
    let Some(p) = g.panel else { return true };
    if g.saved.is_empty() || !restore_supported(g) {
        return true;
    }
    let t0 = crate::cpu::now_us();
    let ok = match g.gen {
        Gen::Skl => restore_skl(g, p),
        Gen::Snb | Gen::Ivb => restore_ivb(g, p),
        _ => true,
    };
    // Running? The pipe's frame counter must move.
    let fc = 0x70040 + p.pipe * 0x1000;
    let before = r(g, fc);
    wait_us(60_000);
    let running = r(g, fc) != before;
    kprintln!("intel: panel {} after deep sleep ({} ms; frame counter {} -> {})", if ok && running { "back" } else { "NOT back" }, (crate::cpu::now_us() - t0) / 1000, before, r(g, fc));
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
