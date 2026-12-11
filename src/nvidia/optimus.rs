//! A laptop's second graphics chip ("Optimus"), and NVIDIA chips from before 2018: stage 1.
//!
//! Many laptops have two graphics chips: Intel's inside the processor, which draws the
//! laptop's own screen, and an NVIDIA one for games. On a good number of them (Dell's
//! Latitude E6x30 and Precision, Lenovo's ThinkPad T and W series) the HDMI and DisplayPort
//! sockets and the docking station's are wired to the NVIDIA chip only, so a second monitor
//! there needs a driver for that chip, however little else Theos wants from it.
//!
//! This is the first stage of one, for chips whose display engine is the one before
//! "nvdisplay" (GeForce 8 to GTX 10: nouveau's NV50 to Pascal), and it only looks:
//!
//! 1. If the chip's registers don't answer though the chip is there, say why (its PCI
//!    command register, power state, the bridge above it) and put right what the firmware
//!    left off: the register window's decoding, power state D0.
//! 2. What it is, whether the firmware started it (ran its VBIOS: 0x2240c bit 1, as nouveau's
//!    gf100_devinit_preinit checks) and whether it has a display engine at all (0x22500).
//! 3. Its VBIOS. Such a chip has no ROM of its own: the image is in the laptop's firmware,
//!    which hands it out through the ACPI method `_ROM` (4096 bytes a call, as nouveau's
//!    shadowacpi.c reads it). From it, the table of sockets (DCB): which the chip has, and
//!    so which socket on the laptop belongs to which chip.
//! 4. For each socket, the hot-plug pin (nouveau gpio/nv50.c) and, over the socket's I2C
//!    lines (i2c/busnv50.c, bit by bit as i2c/bit.c does), the monitor's EDID.
//!
//! Nothing is lit yet: that needs the chip started from its VBIOS scripts, a picture in its
//! memory and the older display engine's channels. What this stage reads (the VBIOS, the
//! registers, the EDIDs) is saved with F12, then S, to build that from.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::str::FromStr;
use core::sync::atomic::{AtomicBool, Ordering::SeqCst};
use spin::Mutex;

use acpi::aml::namespace::{AmlName, NamespaceLevelKind};
use acpi::aml::object::Object;
use acpi::aml::Interpreter;
use acpi::Handler;

use super::bios::{Bios, Init};
use super::{Bar0, Report, REPORT};

/// The chip, for the second look once the firmware's code can be run.
struct Chip {
    /// Its registers (None: they don't answer).
    bar0: Option<u64>,
    chipset: u32,
}

static CHIP: Mutex<Option<Chip>> = Mutex::new(None);
/// There's a chip whose VBIOS should be asked of the firmware (or boot option "testoptimus").
static WANT_ROM: AtomicBool = AtomicBool::new(false);

/// Boot option "testoptimus": read a `_ROM` if the firmware has one, chip or no chip.
pub fn set_test() {
    WANT_ROM.store(true, SeqCst);
}

/// The registers read all ones: say what state the chip is in, and switch on what was only
/// switched off. Returns what register 0 reads afterwards.
pub fn wake(at: (u8, u8, u8), r: &Bar0) -> u32 {
    use crate::pci::{read16, read32, read8, write16, write32};
    let (b, d, f) = at;
    let cmd = read16(b, d, f, 0x04);
    // The power-management capability, if any: the state is in its control register.
    let mut pm = None;
    if read16(b, d, f, 0x06) & 0x10 != 0 {
        let mut cap = read8(b, d, f, 0x34) & 0xfc;
        for _ in 0..32 {
            if cap == 0 {
                break;
            }
            if read8(b, d, f, cap) == 0x01 {
                pm = Some(cap + 4);
                break;
            }
            cap = read8(b, d, f, cap + 1) & 0xfc;
        }
    }
    let state = pm.map(|p| read16(b, d, f, p) & 3);
    // The bridge the chip is behind.
    let bridge = (0..32u8).flat_map(|dev| (0..8u8).map(move |func| (dev, func))).find(|&(dev, func)| {
        read16(0, dev, func, 0) != 0xffff && read8(0, dev, func, 0x0e) & 0x7f == 1 && read8(0, dev, func, 0x19) == b && b != 0
    });
    let bridge_text = match bridge {
        Some((bd, bf)) => {
            let win = read32(0, bd, bf, 0x20);
            format!("bridge 00:{:02x}.{} command {:#06x}, window {:#x}-{:#x}", bd, bf, read16(0, bd, bf, 0x04), (win & 0xfff0) << 16, (win & 0xfff0_0000) | 0xf_ffff)
        }
        None => String::from("no bridge found above it"),
    };
    kprintln!(
        "nvidia: the chip's registers don't answer: command {:#06x}, register window {:#010x}, power state {}; {}",
        cmd,
        read32(b, d, f, 0x10),
        state.map_or(String::from("unknown"), |s| format!("D{}", s)),
        bridge_text
    );
    // Back to D0 (the address registers may be forgotten on the way: kept and put back).
    if let (Some(p), Some(s)) = (pm, state) {
        if s != 0 {
            let kept: Vec<u32> = (0..6u8).map(|k| read32(b, d, f, 0x10 + k * 4)).collect();
            write16(b, d, f, p, read16(b, d, f, p) & !3);
            super::mdelay(20);
            for (k, v) in kept.iter().enumerate() {
                if read32(b, d, f, 0x10 + k as u8 * 4) != *v {
                    write32(b, d, f, 0x10 + k as u8 * 4, *v);
                }
            }
        }
    }
    if let Some((bd, bf)) = bridge {
        let c = read16(0, bd, bf, 0x04);
        if c & 6 != 6 {
            write16(0, bd, bf, 0x04, c | 6);
        }
    }
    if cmd & 6 != 6 {
        write16(b, d, f, 0x04, cmd | 6);
    }
    let boot0 = r.rd(0);
    if boot0 == 0xFFFF_FFFF || boot0 == 0 {
        kprintln!("nvidia: still no answer with its register window and power switched on (the firmware has it powered down)");
        *CHIP.lock() = Some(Chip { bar0: None, chipset: 0 });
        WANT_ROM.store(true, SeqCst);
    } else {
        kprintln!("nvidia: the chip answers now (command {:#06x}, power state D0)", read16(b, d, f, 0x04));
    }
    boot0
}

/// A chip from before "nvdisplay" that answers: what it is and what state it's in.
pub fn old_chip(r: &Bar0, chipset: u32) {
    let fermi_on = chipset >= 0xc0;
    // (Before Fermi the firmware-started test is different, and not needed yet.)
    let started = fermi_on && r.rd(0x02240c) & 2 != 0;
    let no_display = fermi_on && r.rd(0x022500) & 1 != 0;
    kprintln!(
        "nvidia: an older display engine (before 2018); {}; {}",
        if !fermi_on {
            "from before Fermi"
        } else if started {
            "started by the firmware"
        } else {
            "not started by the firmware (its VBIOS scripts haven't run)"
        },
        if no_display { "no display engine: it drives no sockets" } else { "has a display engine" }
    );
    *CHIP.lock() = Some(Chip { bar0: Some(r.base), chipset });
    WANT_ROM.store(true, SeqCst);
    // A card with its own ROM chip (a desktop card): read now. A laptop's chip has none, and
    // the firmware is asked later (`second_look`).
    let shadow = r.rd(0x088050);
    r.wr(0x088050, shadow & !1);
    let mut rom: Vec<u8> = Vec::new();
    if r.rd(0x300000) & 0xffff == 0xAA55 {
        // 4096 bytes at a time, until the images' own lengths say that was all.
        while rom.len() < 0x40000 {
            for _ in 0..0x400 {
                rom.extend_from_slice(&r.rd(0x300000 + rom.len() as u32).to_le_bytes());
            }
            if super::trim_rom(rom.clone()).len() < rom.len() {
                break;
            }
        }
    }
    r.wr(0x088050, shadow);
    if !rom.is_empty() {
        kprintln!("nvidia: VBIOS read from the card's ROM chip");
        WANT_ROM.store(false, SeqCst);
        describe(super::trim_rom(rom), "the card's ROM chip");
    }
}

/// Once the firmware's code can be run (on a worker core): ask it for the chip's VBIOS, and
/// read what stage 1 reads with it.
pub fn second_look<H: Handler>(i: &Interpreter<H>) {
    if !WANT_ROM.swap(false, SeqCst) {
        return;
    }
    let mut devices = Vec::new();
    let _ = i.namespace.lock().traverse(|path, level| {
        if level.kind == NamespaceLevelKind::Device {
            devices.push(path.clone());
        }
        Ok(true)
    });
    let has_rom = |dev: &AmlName| AmlName::from_str("_ROM").and_then(|n| n.resolve(dev)).is_ok_and(|p| i.namespace.lock().get(p).is_ok());
    let Some(dev) = devices.into_iter().find(has_rom) else {
        kprintln!("nvidia: the firmware has no copy of the chip's VBIOS (no _ROM method)");
        return;
    };
    let t0 = crate::cpu::now_us();
    let mut rom: Vec<u8> = Vec::new();
    // 4096 bytes a call; images are 60 to 200 KiB. A chunk of zeros is past the end.
    for off in (0..0x40000u64).step_by(0x1000) {
        let args = vec![Object::Integer(off).wrap(), Object::Integer(0x1000).wrap()];
        let chunk = match crate::battery::eval(i, &dev, "_ROM", args) {
            Ok(Some(o)) => match &*o {
                Object::Buffer(b) => b.clone(),
                _ => Vec::new(),
            },
            Ok(None) => Vec::new(),
            Err(e) => {
                kprintln!("nvidia: {}._ROM({:#x}) failed: {:?}", dev.as_string(), off, e);
                Vec::new()
            }
        };
        if chunk.is_empty() || chunk.iter().all(|&x| x == 0) {
            break;
        }
        rom.extend_from_slice(&chunk);
        rom.resize(off as usize + 0x1000, 0);
    }
    if !rom.starts_with(&[0x55, 0xAA]) {
        kprintln!("nvidia: {}._ROM gave no VBIOS ({} bytes, starting {:02x?})", dev.as_string(), rom.len(), &rom[..rom.len().min(4)]);
        return;
    }
    let rom = super::trim_rom(rom);
    kprintln!("nvidia: VBIOS from the firmware ({}._ROM): {} KiB in {} ms", dev.as_string(), rom.len() / 1024, (crate::cpu::now_us() - t0) / 1000);
    describe(rom, "the laptop's firmware");
}

/// With the VBIOS in hand: the sockets, and if a monitor is on one of them, the chip started.
fn describe(rom: Vec<u8>, from: &str) {
    if look(&rom, from) {
        start("a monitor is plugged into one of its sockets");
    }
}

/// There's something new to save with the log (asked once).
pub fn take_new() -> bool {
    NEW.swap(false, SeqCst)
}

static NEW: AtomicBool = AtomicBool::new(false);

/// Stage 2: start a Fermi chip the firmware left unstarted, by running its VBIOS's start-up
/// scripts as nouveau does (nvbios_post, then each output's own first script:
/// nv50_devinit_init), and look at its sockets again. Only once, only with every script
/// followed to its end beforehand without running it, so an opcode Theos doesn't know stops
/// it before anything is written. False if it wasn't started.
pub fn start(why: &str) -> bool {
    static TRIED: AtomicBool = AtomicBool::new(false);
    let (base, chipset) = match CHIP.lock().as_ref() {
        Some(Chip { bar0: Some(b), chipset }) => (*b, *chipset),
        _ => return false,
    };
    let r = Bar0 { base };
    // Fermi with the older pins (GF100 to GF108), unstarted, with a display engine.
    if !(0xc0..=0xcf).contains(&chipset) || r.rd(0x02240c) & 2 != 0 || r.rd(0x022500) & 1 != 0 {
        return false;
    }
    let Some((rom, from)) = REPORT.lock().as_ref().filter(|r| !r.vbios.is_empty()).map(|r| (r.vbios.clone(), r.summary.clone())) else { return false };
    if TRIED.swap(true, SeqCst) {
        return false;
    }
    let bios = Bios { b: &rom };
    let mut init = Init::new(&r, &bios, None, None, -1, 0, -1);
    init.gpio_nv50 = true;
    let scripts = init.post_scripts();
    if scripts.is_empty() {
        kprintln!("nvidia: not started: its VBIOS lists no start-up scripts");
        return false;
    }
    for &s in &scripts {
        if let Err(e) = init.run_quiet(s, false) {
            kprintln!("nvidia: not started: the start-up script at {:#06x} can't be followed ({})", s, e);
            return false;
        }
    }
    kprintln!("nvidia: starting the chip ({}): {} scripts from its VBIOS at {:x?}", why, scripts.len(), scripts);
    let t0 = crate::cpu::now_us();
    r.mask(0x000200, 1, 1); // the I2C ports reachable (nouveau nv04_devinit_preinit)
    for &s in &scripts {
        let before = init.writes;
        if let Err(e) = init.run_quiet(s, true) {
            kprintln!("nvidia: the script at {:#06x} stopped after {} register writes: {}", s, init.writes - before, e);
            NEW.store(true, SeqCst);
            return false;
        }
        kprintln!("nvidia:   script {:#06x}: {} register writes", s, init.writes - before);
    }
    // The pins to their starting states, then each output's own first script.
    if let Err(e) = init.gpio_defaults() {
        kprintln!("nvidia: setting the pins failed: {}", e);
    }
    let (mut writes, mut skipped) = (init.writes, init.skipped);
    for o in bios.dcb_outputs() {
        let Some(info) = bios.outp_match(o.hasht, o.hashm) else { continue };
        if info.script[0] == 0 {
            continue;
        }
        let mut one = Init::new(&r, &bios, Some(o), None, (o.or as u32).trailing_zeros() as i32, 1, -1);
        one.gpio_nv50 = true;
        match one.run_quiet(info.script[0] as u32, true) {
            Ok(()) => kprintln!("nvidia:   output entry {}'s script {:#06x}: {} register writes", o.index, info.script[0], one.writes),
            Err(e) => kprintln!("nvidia:   output entry {}'s script {:#06x} stopped: {}", o.index, info.script[0], e),
        }
        writes += one.writes;
        skipped += one.skipped;
    }
    let started = r.rd(0x02240c) & 2 != 0;
    kprintln!(
        "nvidia: the chip {} ({} register writes, {} things left out, {} ms); memory: {} partition(s), {} MiB each",
        if started { "says it's started" } else { "doesn't say it's started (0x2240c bit 1 clear)" },
        writes,
        skipped,
        (crate::cpu::now_us() - t0) / 1000,
        r.rd(0x022438),
        r.rd(0x10f20c)
    );
    look(&rom, from.split(", VBIOS from ").nth(1).and_then(|s| s.split(',').next()).unwrap_or("the firmware"));
    if started {
        light_tmds(&r, &rom);
    }
    started
}

/// Stage 3: the first HDMI or DVI socket with a monitor that answered, lit (`evo.rs`).
fn light_tmds(r: &Bar0, rom: &[u8]) {
    let bios = Bios { b: rom };
    let outs = bios.dcb_outputs();
    let conns: Vec<(u8, Vec<u8>, String)> = REPORT.lock().as_ref().map(|rep| rep.connectors.iter().filter(|c| !c.edid.is_empty()).map(|c| (c.index, c.edid.clone(), c.label.clone())).collect()).unwrap_or_default();
    for (index, edid, label) in conns {
        if label.starts_with("LVDS") || label.starts_with("eDP") {
            continue;
        }
        let Some(o) = outs.iter().find(|o| o.connector == index && o.ty == 2) else { continue };
        kprintln!("nvidia: {}: lighting it", label);
        match super::evo::light(r, rom, *o, &edid) {
            Ok(what) => kprintln!("nvidia: {}: lit, {}", label, what),
            Err(e) => kprintln!("nvidia: {}: not lit: {}", label, e),
        }
        // (The registers as they are now, for the log saved with them.)
        let mut regs = Vec::new();
        for &(start, count) in SNAPSHOT.iter() {
            regs.extend_from_slice(&start.to_le_bytes());
            regs.extend_from_slice(&count.to_le_bytes());
            for k in 0..count {
                regs.extend_from_slice(&r.rd(start + k * 4).to_le_bytes());
            }
        }
        if let Some(rep) = REPORT.lock().as_mut() {
            rep.regs = regs;
        }
        NEW.store(true, SeqCst);
        return;
    }
}

/// The sockets the VBIOS lists, what's plugged into them, and the files for F12, then S.
/// True if a socket's hot-plug pin says a monitor is there.
fn look(rom: &[u8], from: &str) -> bool {
    let chip = CHIP.lock();
    let r = chip.as_ref().and_then(|c| c.bar0).map(|base| Bar0 { base });
    let chipset = chip.as_ref().map_or(0, |c| c.chipset);
    let bios = Bios { b: rom };
    // Which registers the pins and I2C ports are in: GeForce 8 to Fermi (nouveau's nv50 and
    // g94 code), or the last Fermi chips to Pascal (gf119); anything else isn't asked.
    let newer = match chipset {
        0x50..=0xcf => Some(false),
        0xd0..=0x13f => Some(true),
        _ => None,
    };
    // The hot-plug pins: four bits a line in four registers with the level in bit 2, or a
    // register a line with it in bit 14.
    let level = |line: u8| -> Option<bool> {
        let r = r.as_ref()?;
        if newer? {
            return Some(r.rd(0x00d610 + line as u32 * 4) & 0x4000 != 0);
        }
        let reg = [0xe104u32, 0xe108, 0xe280, 0xe284].get((line >> 3) as usize)?;
        Some(r.rd(*reg) & (4 << ((line & 7) * 4)) != 0)
    };
    let mut conns = super::connectors(rom, &level);
    let outs = bios.dcb_outputs();
    if conns.is_empty() && outs.is_empty() {
        kprintln!("nvidia: this chip has no sockets of its own (it only draws for the built-in chip's screen)");
    }
    // Each socket's monitor, over the socket's I2C lines (the chip must answer).
    if let (Some(r), Some(newer)) = (r.as_ref(), newer) {
        for c in conns.iter_mut() {
            let Some(o) = outs.iter().find(|o| o.connector == c.index && matches!(o.ty, 0 | 2)) else { continue };
            let Some((drive, share)) = bios.i2c_port(o.i2c_index) else { continue };
            match edid(r, newer, chipset, drive, share) {
                Ok(e) => {
                    let (name, mode) = super::parse_edid(&e);
                    kprintln!("nvidia:   {}: monitor \"{}\"{}", c.label, name.as_deref().unwrap_or("unnamed"), mode.map(|(w, h, hz)| format!(", {}x{} at {}.{:02} Hz", w, h, hz / 100, hz % 100)).unwrap_or_default());
                    c.monitor = name;
                    c.mode = mode;
                    c.edid = e;
                }
                Err(e) => kprintln!("nvidia:   {}: no monitor answers on its I2C lines (port {}: {})", c.label, drive, e),
            }
        }
    }
    let external: Vec<&str> = conns.iter().map(|c| c.label.as_str()).filter(|l| !l.starts_with("eDP") && !l.starts_with("LVDS")).collect();
    if !external.is_empty() {
        kprintln!("nvidia: these sockets are wired to this chip, which Theos can't light yet: {}", external.join(", "));
    }
    // The registers stage 2 will be built from.
    let mut regs = Vec::new();
    if let Some(r) = r.as_ref() {
        for &(start, count) in SNAPSHOT.iter() {
            regs.extend_from_slice(&start.to_le_bytes());
            regs.extend_from_slice(&count.to_le_bytes());
            for k in 0..count {
                regs.extend_from_slice(&r.rd(start + k * 4).to_le_bytes());
            }
        }
    }
    let summary = format!("NVIDIA chipset {:#x}, VBIOS from {}, {} socket(s)", chipset, from, conns.len());
    drop(chip);
    let plugged = conns.iter().any(|c| c.plugged == Some(true) && !c.label.starts_with("eDP") && !c.label.starts_with("LVDS"));
    *REPORT.lock() = Some(Report { summary, connectors: conns, vbios: rom.to_vec(), regs, vram: Vec::new() });
    NEW.store(true, SeqCst);
    plugged
}

/// Register ranges saved to the stick (start, number of 32-bit registers): the older display
/// engine's, as nouveau's nv50 and gf100 code names them.
const SNAPSHOT: [(u32, u32); 22] = [
    (0x000000, 0xa0),   // PMC: identification, interrupts, engine enables (0x200)
    (0x001700, 0x10),   // PRAMIN window, BAR1 and BAR3 instance blocks
    (0x00e000, 0x200),  // GPIO lines, I2C ports, AUX channels (0xe4c0 and up)
    (0x022400, 0x80),   // straps: memory partitions (0x22438), started (0x2240c), engines off (0x22500)
    (0x088000, 0x40),   // PCI configuration (mirror)
    (0x100c00, 0x40),   // memory controller
    (0x10f200, 0x40),   // memory: size of each partition (0x10f20c)
    (0x137000, 0x80),   // clock sources
    (0x610000, 0x100),  // display: interrupts, the object table's address (0x610010), channels
    (0x610200, 0x40),   // display channels' control and state
    (0x610780, 0xc0),   // heads' and outputs' armed state
    (0x610a80, 0x40),   // head 0's asked and armed timings and clock (0x610ad0)
    (0x610400, 0xe0),   // the rest of the channels' state, up to the outputs'
    (0x610b80, 0x120),  // head 0's other asked and armed state (0x610c50 and up), head 1's
    (0x640000, 0x2),    // the core channel's write and read places
    (0x614000, 0x80),   // display clocks
    (0x614100, 0x40),   // head 0 pixel clock (PLL)
    (0x614900, 0x40),   // head 1 pixel clock (PLL)
    (0x61a000, 0x40),   // DAC 0 (VGA)
    (0x61c000, 0x800),  // SORs 0 to 3 (HDMI, DVI, DisplayPort, LVDS outputs)
    (0x614200, 0x40),   // head 0's clock divider
    (0x615b00, 0x40),   // SOR 3's clock divider
];

// ---- I2C, a bit at a time (nouveau i2c/bit.c over i2c/busnv50.c) -------------------------

struct I2c<'a> {
    r: &'a Bar0,
    addr: u32,
    data: u32,
    /// The gf119 kind of port: the lines are read in bits 4 and 5, not 0 and 1.
    newer: bool,
}

impl I2c<'_> {
    fn scl(&mut self, high: bool) {
        self.data = if high { self.data | 1 } else { self.data & !1 };
        self.r.wr(self.addr, self.data);
    }
    fn sda(&mut self, high: bool) {
        self.data = if high { self.data | 2 } else { self.data & !2 };
        self.r.wr(self.addr, self.data);
    }
    fn scl_is(&self) -> bool {
        self.r.rd(self.addr) & if self.newer { 0x10 } else { 1 } != 0
    }
    fn sda_is(&self) -> bool {
        self.r.rd(self.addr) & if self.newer { 0x20 } else { 2 } != 0
    }
    /// Let the clock go high, and wait for it (a slow device may hold it down a while).
    fn raise(&mut self) -> Result<(), &'static str> {
        self.scl(true);
        let end = crate::cpu::now_us() + 2200;
        while !self.scl_is() {
            if crate::cpu::now_us() > end {
                return Err("the clock line stays low");
            }
        }
        super::udelay(5);
        Ok(())
    }
    fn start(&mut self) -> Result<(), &'static str> {
        if !self.scl_is() || !self.sda_is() {
            self.scl(false);
            self.sda(true);
            self.raise()?;
        }
        self.sda(false);
        super::udelay(5);
        self.scl(false);
        super::udelay(5);
        Ok(())
    }
    fn stop(&mut self) {
        self.scl(false);
        self.sda(false);
        super::udelay(5);
        self.scl(true);
        super::udelay(5);
        self.sda(true);
        super::udelay(5);
    }
    fn bit_out(&mut self, bit: bool) -> Result<(), &'static str> {
        self.sda(bit);
        super::udelay(5);
        self.raise()?;
        self.scl(false);
        super::udelay(5);
        Ok(())
    }
    fn bit_in(&mut self) -> Result<bool, &'static str> {
        self.sda(true);
        super::udelay(5);
        self.raise()?;
        let bit = self.sda_is();
        self.scl(false);
        super::udelay(5);
        Ok(bit)
    }
    /// A byte out; true if the device acknowledged it.
    fn put(&mut self, byte: u8) -> Result<bool, &'static str> {
        for k in (0..8).rev() {
            self.bit_out(byte >> k & 1 != 0)?;
        }
        Ok(!self.bit_in()?)
    }
    fn get(&mut self, last: bool) -> Result<u8, &'static str> {
        let mut byte = 0;
        for _ in 0..8 {
            byte = byte << 1 | self.bit_in()? as u8;
        }
        self.bit_out(last)?;
        Ok(byte)
    }
}

/// The EDID of the monitor on I2C port `drive` (address 0x50): its first block, and the
/// first extension if it has one.
fn edid(r: &Bar0, newer: bool, chipset: u32, drive: u8, share: Option<u8>) -> Result<Vec<u8>, &'static str> {
    const PORTS: [u32; 10] = [0x00e138, 0x00e150, 0x00e168, 0x00e180, 0x00e254, 0x00e274, 0x00e764, 0x00e780, 0x00e79c, 0x00e7b8];
    let addr = if newer {
        if drive >= 16 {
            return Err("no such port");
        }
        0x00d014 + drive as u32 * 0x20
    } else {
        *PORTS.get(drive as usize).ok_or("no such port")?
    };
    // Pins shared with a DisplayPort AUX channel: to I2C (nouveau g94_i2c_pad_mode, and
    // gm200_i2c_pad_mode from Maxwell's second generation on).
    if let Some(pad) = share.filter(|&p| p < 8) {
        let base = if chipset >= 0x120 { 0x00d970 } else { 0x00e500 } + pad as u32 * 0x50;
        r.mask(base, 0x0000_c003, 0x0000_c001);
        r.mask(base + 0x0c, 0x0000_0001, 0);
    }
    let mut bus = I2c { r, addr, data: 7, newer };
    r.wr(addr, 7);
    super::udelay(20);
    let mut out = Vec::new();
    for block in 0..2u8 {
        let read = (|| -> Result<Vec<u8>, &'static str> {
            bus.start()?;
            if !bus.put(0xA0)? {
                return Err("nothing at the monitor's address");
            }
            if !bus.put(block * 128)? {
                return Err("the monitor refused the offset");
            }
            bus.start()?;
            if !bus.put(0xA1)? {
                return Err("nothing at the monitor's address (reading)");
            }
            (0..128).map(|k| bus.get(k == 127)).collect()
        })();
        bus.stop();
        match read {
            Ok(b) if block == 0 && b[..8] != [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0] => return Err("what answered isn't an EDID"),
            Ok(b) => out.extend_from_slice(&b),
            Err(e) if block == 0 => return Err(e),
            Err(_) => break,
        }
        if out[126] == 0 {
            break;
        }
    }
    Ok(out)
}
