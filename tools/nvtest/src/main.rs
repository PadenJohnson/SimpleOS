//! nvtest: Theos's driver for a laptop's second NVIDIA chip (src/nvidia/bios.rs and evo.rs)
//! on the host PC, against a pretend chip. It needs the chip's VBIOS, which isn't kept in
//! this repository (it's NVIDIA's): Theos saves the one it reads as NVVBIOS.ROM on its stick
//! (F12, then S).
//!
//!   nvtest <vbios.rom>          every start-up script of the ROM walked (nothing executed)
//!   nvtest <vbios.rom> run      and executed, against registers that read back what's written
//!   nvtest <vbios.rom> hdmi     the pixel clock PLLs, and each TMDS output's scripts
//!   nvtest <vbios.rom> light    an HDMI monitor lit on a pretend display engine (below)
//!
//! The pretend display engine is a model of NVIDIA's "EVO" core channel made from nouveau's
//! class headers (cl507d.h, cl827d.h) and its nv50 display code: it reads the command buffer
//! from where the driver said it is (video memory through the BAR0 window, or the computer's
//! memory), refuses methods the class doesn't have and names it can't find in its object
//! table, stops for the three supervisor requests on UPDATE, and shows BAR1 through the page
//! tables. It checks the driver against itself and those headers (the order of things, the
//! fall-backs, the bookkeeping), not against the real chip: what the chip does differently,
//! only a laptop's log tells.

extern crate alloc;
macro_rules! kprintln { ($($a:tt)*) => { println!($($a)*) } }

/// The kernel's pieces the driver uses, pretended.
mod memory {
    use std::sync::Mutex;
    /// The buffers handed out: (pretend physical address, where it really is, bytes).
    static BUFFERS: Mutex<Vec<(u64, usize, usize)>> = Mutex::new(Vec::new());
    pub struct Dma {
        mem: Vec<u32>,
        phys: u64,
    }
    impl Dma {
        fn at(base: u64, size: usize) -> Dma {
            let mem = vec![0u32; size.div_ceil(4)];
            let mut b = BUFFERS.lock().unwrap();
            let phys = base + b.len() as u64 * 0x1_0000;
            b.push((phys, mem.as_ptr() as usize, size));
            Dma { mem, phys }
        }
        /// (As on a computer with much memory: above 4 GiB.)
        pub fn new(size: usize, _align: usize) -> Dma {
            Dma::at(0x1_01a4_e000, size)
        }
        pub fn below_4g(size: usize, _align: usize) -> Option<Dma> {
            Some(Dma::at(0x0200_0000, size))
        }
        pub fn phys(&self) -> u64 {
            self.phys
        }
        pub fn ptr<T>(&self) -> *mut T {
            self.mem.as_ptr() as *mut T
        }
        #[allow(dead_code)]
        pub fn len(&self) -> usize {
            self.mem.len() * 4
        }
    }
    /// What a device reading the computer's memory at `phys` gets.
    pub fn read(phys: u64) -> Option<u32> {
        let b = BUFFERS.lock().unwrap();
        let &(base, ptr, _) = b.iter().find(|&&(base, _, size)| phys >= base && phys + 4 <= base + size as u64)?;
        Some(unsafe { core::ptr::read_volatile((ptr + (phys - base) as usize) as *const u32) })
    }
}
mod cpu {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static NOW: AtomicU64 = AtomicU64::new(0);
    /// (A clock that moves a tenth of a millisecond every time it's asked.)
    pub fn now_us() -> u64 {
        NOW.fetch_add(100, Relaxed)
    }
    pub fn write_fence() {}
}
mod pci {
    pub struct Dev {
        pub vendor: u16,
        pub class: u8,
    }
    impl Dev {
        pub fn bar(&self, n: usize) -> Option<(u64, u64)> {
            (n == 1).then_some((0xe000_0000, 256 << 20))
        }
    }
    pub fn scan() -> Vec<Dev> {
        vec![Dev { vendor: 0x10de, class: 0x03 }]
    }
}
mod mmio {
    use std::sync::Mutex;
    /// What the processor writes through BAR1 (the pretend chip takes it when it's flushed).
    pub static BAR1: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    pub fn map_wc(_base: u64, size: u64) -> u64 {
        let mut b = BAR1.lock().unwrap();
        b.resize(size as usize / 4, 0);
        b.as_ptr() as u64
    }
}
mod gfx {
    pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
        (r as u32) << 16 | (g as u32) << 8 | b as u32
    }
    pub struct Canvas {
        pub px: Vec<u32>,
    }
    impl Canvas {
        pub fn new(w: usize, h: usize) -> Canvas {
            Canvas { px: vec![super::PICTURE; w * h] }
        }
        pub fn gradient_v(&mut self, _: i32, _: i32, _: i32, _: i32, _: u32, _: u32) {}
        pub fn fill_rect(&mut self, _: i32, _: i32, _: i32, _: i32, _: u32) {}
        pub fn text_face_wait(&mut self, _: i32, _: i32, _: &str, _: super::font::Face, _: u16, _: u32) -> i32 {
            0
        }
    }
}
mod font {
    #[derive(Clone, Copy)]
    pub enum Face {
        Sans,
        SansBold,
    }
    pub fn width(_: &str, _: Face, _: u16) -> i32 {
        0
    }
}
/// What the pretend test picture is filled with.
const PICTURE: u32 = 0x0012_3456;

#[allow(dead_code)]
mod nvidia;
#[path = "../../../src/edid.rs"]
mod edid;

use nvidia::bios::{pll_calc, Bios, Init};
use nvidia::{Bar0, Chip, Faults, Need};

static mut BAD: u32 = 0;
static mut CHECKS: u32 = 0;

fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    unsafe { CHECKS += 1 };
    if ok {
        println!("ok    {}", name);
    } else {
        unsafe { BAD += 1 };
        println!("FAIL  {}: {:?}", name, detail);
    }
}

/// A monitor's EDID that lists 1080p60 by its CTA number (16) and as a detailed timing.
fn edid() -> Vec<u8> {
    let mut e = vec![0u8; 256];
    e[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
    e[126] = 1;
    // 148.5 MHz, 1920 + 280 by 1080 + 45, sync 88/44 and 4/5, both positive.
    let d = [0x02, 0x3a, 0x80, 0x18, 0x71, 0x38, 0x2d, 0x40, 0x58, 0x2c, 0x45, 0x00, 0, 0, 0, 0, 0, 0x1e];
    e[54..72].copy_from_slice(&d);
    e[128] = 2;
    e[129] = 3;
    e[130] = 4 + 3;
    e[132] = 2 << 5 | 2;
    e[133] = 16;
    e[134] = 4;
    for half in 0..2 {
        let s: u32 = e[half * 128..half * 128 + 127].iter().map(|&b| b as u32).sum();
        e[half * 128 + 127] = (256 - s % 256) as u8;
    }
    e
}

/// A monitor like a 1440p gaming one (an LG UltraGear's kinds of timings): 2560 x 1440 at
/// 99.95 Hz preferred, the extension's 59.95 and 144 Hz, CTA 1080p60, 1080p50 and 1080p120,
/// and standard timings 1920 x 1080 at 60 and 75 and 1280 x 1024 at 60.
fn edid_1440() -> Vec<u8> {
    let mut e = vec![0u8; 256];
    e[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
    e[18] = 1;
    e[19] = 4;
    e[126] = 1;
    // A detailed timing: clock (10 kHz), active and blanking, sync offsets and widths.
    let dtd = |khz: u32, ha: u32, hb: u32, va: u32, vb: u32, hso: u32, hsw: u32, vso: u32, vsw: u32| -> [u8; 18] {
        let c = khz / 10;
        [c as u8, (c >> 8) as u8, ha as u8, hb as u8, ((ha >> 8) << 4 | hb >> 8) as u8, va as u8, vb as u8, ((va >> 8) << 4 | vb >> 8) as u8, hso as u8, hsw as u8, ((vso & 15) << 4 | vsw & 15) as u8, ((hso >> 8) << 6 | (hsw >> 8) << 4 | (vso >> 4) << 2 | vsw >> 4) as u8, 0, 0, 0, 0, 0, 0x1a]
    };
    e[54..72].copy_from_slice(&dtd(410_500, 2560, 160, 1440, 70, 48, 32, 3, 5));
    // Standard timings: 1920x1080@60, 1920x1080@75, 1280x1024@60; the rest unused.
    let std = [((1920 / 8 - 31) as u8, 3 << 6), ((1920 / 8 - 31) as u8, 3 << 6 | 15), ((1280 / 8 - 31) as u8, 2 << 6)];
    for k in 0..8 {
        let (a, b) = std.get(k).copied().unwrap_or((1, 1));
        e[38 + 2 * k] = a;
        e[39 + 2 * k] = b;
    }
    e[128] = 2;
    e[129] = 3;
    // Video data block: VICs 16, 31, 63, and 97 (4K at 60 Hz, as such monitors list for
    // TVs and consoles, which they scale down).
    e[132] = 2 << 5 | 4;
    e[133] = 16;
    e[134] = 31;
    e[135] = 63;
    e[136] = 97;
    e[130] = 4 + 5;
    let x = 128 + 9;
    e[x..x + 18].copy_from_slice(&dtd(241_500, 2560, 160, 1440, 41, 48, 32, 3, 5));
    e[x + 18..x + 36].copy_from_slice(&dtd(592_360, 2560, 160, 1440, 72, 48, 32, 3, 5));
    for half in 0..2 {
        let s: u32 = e[half * 128..half * 128 + 127].iter().map(|&b| b as u32).sum();
        e[half * 128 + 127] = (256 - s % 256) as u8;
    }
    e
}

fn edid_checks() {
    let e = edid_1440();
    let ts = edid::timings(&e);
    let rates = edid::rates_at(&e, 2560, 1440);
    let near = |v: &[u32], want: &[u32]| v.len() == want.len() && v.iter().zip(want).all(|(a, b)| a.abs_diff(*b) <= 3);
    check("edid: 2560 x 1440 at 144, 99.95 and 59.95 Hz (the base block's and the extension's detailed timings)", near(&rates, &[14400, 9995, 5995]), &rates);
    let r1080 = edid::rates_at(&e, 1920, 1080);
    check("edid: 1920 x 1080 at 120 (CTA 63), 75 (standard, by CVT), 60 (CTA 16 and the standard one once) and 50 Hz (CTA 31)", r1080.len() == 4 && r1080[0] == 12000 && (7480..=7520).contains(&r1080[1]) && r1080[2] == 6000 && r1080[3] == 5000, &r1080);
    check("edid: the preferred timing first", ts.first().is_some_and(|t| (t.hact, t.vact) == (2560, 1440) && t.hz100().abs_diff(9995) <= 3), ts.first());
    // CVT's reduced blanking against VESA's own figures: 2560 x 1440 at 60 Hz is 241.5 MHz,
    // 2720 by 1481.
    let cvt = edid::standard(2560, 1440, 60);
    check("edid: CVT reduced blanking as VESA's tables (2560 x 1440 at 60: 241.5 MHz, 2720 x 1481)", cvt.is_some_and(|t| (t.clock_khz, t.htot, t.vtot) == (241_500, 2720, 1481)), cvt);
    // Picking: the biggest picture a link carries, at the rate nearest the one asked.
    let p = edid::pick(&e, 14400, None, |t| t.clock_khz <= 600_000).map(|t| (t.hact, t.hz100()));
    check("edid: asked for 144 Hz, a link carrying 600 MHz gets 2560 x 1440 at 144", p.is_some_and(|(w, hz)| w == 2560 && hz.abs_diff(14400) <= 3), p);
    let p = edid::pick(&e, 6000, None, |t| t.clock_khz <= 600_000).map(|t| (t.hact, t.hz100()));
    check("edid: asked for 60 Hz on a 600 MHz link: its own 2560 x 1440 at 59.95, not the 4K at 60 it also lists", p.is_some_and(|(w, hz)| w == 2560 && hz.abs_diff(5995) <= 3), p);
    let p = edid::pick(&e, 14400, None, |t| t.clock_khz <= 165_000).map(|t| (t.hact, t.hz100()));
    check("edid: asked for 144 Hz, a 165 MHz HDMI link gets 1920 x 1080 at its fastest it carries (60)", p == Some((1920, 6000)), p);
    // The HDMI driver: by itself 1080p60; asked for 50 Hz, 1080p50.
    let m = nvidia::evo::pick_mode(&e).map(|m| (m.hdisplay, m.khz));
    check("edid: the HDMI driver by itself: 1080p60 (148.5 MHz)", m == Some((1920, 148_500)), m);
    nvidia::evo::REFRESH.store(5000, std::sync::atomic::Ordering::SeqCst);
    let m = nvidia::evo::pick_mode(&e).map(|m| (m.hdisplay, m.vtotal, m.htotal));
    nvidia::evo::REFRESH.store(0, std::sync::atomic::Ordering::SeqCst);
    check("edid: asked for 50 Hz, the HDMI driver lights 1080p50 (CTA 31)", m == Some((1920, 1125, 2640)), m);
}

/// An HDMI monitor lit on the pretend chip, with this going wrong. The driver's answer, and
/// the chip as it's left.
fn light_with(rom: &[u8], faults: Faults) -> (Result<String, String>, Chip) {
    let bios = Bios { b: rom };
    let r = Bar0::plain();
    *r.chip.borrow_mut() = Some(Chip::with(faults));
    let o = bios.dcb_outputs().into_iter().filter(|o| o.ty == 2).max_by_key(|o| o.connector).expect("the ROM lists no TMDS output");
    let res = nvidia::evo::light(&r, rom, o, &edid());
    let chip = r.chip.borrow_mut().take().unwrap();
    (res, chip)
}

fn light(rom: &[u8]) {
    edid_checks();
    // All well: the commands in video memory, nothing refused, 1080p on the output.
    let (res, chip) = light_with(rom, Faults::default());
    println!("-> {:?}", res);
    let lit = chip.lit;
    check("lit: the engine read its commands from video memory", chip.read_from == 1, chip.read_from);
    check("lit: nothing refused, and the engine said what it can do (GET_CAPABILITIES through the notifier, as nouveau asks first)", chip.refused.is_empty() && chip.caps_read, (&chip.refused, chip.caps_read));
    check("lit: 1920x1080 at 148.5 MHz on a single TMDS link", lit.is_some_and(|l| (l.w, l.h, l.khz, l.protocol) == (1920, 1080, 148_500, 1)), lit);
    check("lit: the pixel clock was set before the last supervisor request", chip.pll_set, ());
    check("lit: the test picture is where the engine shows from", lit.is_some_and(|l| chip.vram(l.picture_at) == PICTURE && chip.vram(l.picture_at + l.pitch as u64 * 1079 + 1919 * 4) == PICTURE), lit);
    check("lit: BAR1 shows the picture, and the driver says the desktop can draw to it", res.as_ref().is_ok_and(|s| s.contains("BAR1")) && chip.bar1 == lit.map(|l| l.picture_at), (&res, chip.bar1));
    check("lit: the desktop is given the screen", nvidia::evo::second_screen().is_some_and(|s| (s.1, s.2) == (1920, 1080)) && nvidia::evo::take_fresh(), ());
    // As on the Latitude E6530, had the buffer been in the computer's memory: with video
    // memory not read right either, the driver falls back to memory below 4 GiB.
    let (res, chip) = light_with(rom, Faults { vram: true, host_high: true, ..Default::default() });
    println!("-> {:?}", res);
    check("fall-back: video memory read wrong, the computer's memory below 4 GiB is used, and it lights", res.is_ok() && chip.read_from == 3 && chip.lit.is_some(), (&res, chip.read_from));
    // Nowhere works: said, and nothing lit.
    let (res, chip) = light_with(rom, Faults { vram: true, host: true, ..Default::default() });
    println!("-> {:?}", res);
    check("nowhere: the driver says so and lights nothing", res.as_ref().is_err_and(|e| e.contains("nowhere")) && chip.lit.is_none(), &res);
    // The E6530's own trouble, as it was (the first place tried being the computer's memory
    // above 4 GiB): the probe catches it before any mode is set.
    let (res, chip) = light_with(rom, Faults { host_high: true, ..Default::default() });
    check("the E6530's trouble doesn't arise with the buffer in video memory", res.is_ok() && chip.read_from == 1, &res);
    // The engine refusing the update as "invalid state" (the E6530, 6 and 7 December) until
    // it has had one more of the things nouveau does first: each is tried in turn, in one go.
    for (need, refusals) in [(Need::Cursors, 1), (Need::Bounds, 2), (Need::Base, 3)] {
        let (res, chip) = light_with(rom, Faults { needs: Some(need), ..Default::default() });
        let updates = chip.refused.iter().filter(|r| r.0 == 0x0080 && r.2 == 5).count();
        check(&format!("refused as invalid state until {:?}: tried in turn, and it lights after {} refusal(s)", need, refusals), res.is_ok() && chip.lit.is_some() && updates == refusals, (&res, &chip.refused));
    }
    let (res, chip) = light_with(rom, Faults { needs: Some(Need::Never), ..Default::default() });
    check("refused every time: the driver says so, with each refusal's code, and lights nothing", res.as_ref().is_err_and(|e| e.contains("refused every update") && e.contains("0x0e")) && chip.lit.is_none(), &res);
    // One command refused (the colour setting): said, passed over, and it still lights.
    let (res, chip) = light_with(rom, Faults { refuse: Some(0x08a8), ..Default::default() });
    println!("-> {:?}", res);
    check("a refused command is said and passed over; the rest still lights", res.is_ok() && chip.refused.len() == 1 && chip.refused[0].0 == 0x08a8 && chip.lit.is_some(), (&res, &chip.refused));
}

fn hdmi(rom: &[u8]) {
    let bios = Bios { b: rom };
    let r = Bar0::plain();
    for head in 0..2u8 {
        match bios.pll(0x80 + head) {
            Some(p) => println!("head {} pixel PLL: reg {:#x} ref {} vco {}-{} in {}-{} M {}-{} N {}-{} P {}-{}; 148500 kHz -> {:?}", head, p.reg, p.refclk, p.vco_min, p.vco_max, p.in_min, p.in_max, p.m_min, p.m_max, p.n_min, p.n_max, p.p_min, p.p_max, pll_calc(&p, 148500)),
            None => println!("head {} pixel PLL: none", head),
        }
    }
    for o in bios.dcb_outputs().into_iter().filter(|o| o.ty == 2) {
        let link = if o.link == 2 { 2u32 } else { 1 };
        let mask = 0x100 | (link.trailing_zeros() + 1) << 6 | o.or as u32;
        println!("DCB {} TMDS connector {} or {:#x} link {} hasht {:#x} hashm {:#x}: mask {:#x}", o.index, o.connector, o.or, o.link, o.hasht, o.hashm, mask);
        let Some(iedt) = bios.outp_match(o.hasht, mask as u16) else {
            println!("  no IEDT");
            continue;
        };
        println!("  IEDT at {:#x}, off scripts {:x?}", iedt.addr, iedt.script);
        let Some(clk) = bios.ocfg_match(&iedt, link as u8, 0) else {
            println!("  no ocfg for proto {}", link);
            continue;
        };
        for id in 0..2 {
            let s = bios.oclk_match(clk[id], 148500);
            println!("  OnInt{} clkcmp {:#x} -> script {:#x}", id + 2, clk[id], s);
            if s != 0 {
                let mut init = Init::new(&r, &bios, Some(o), None, (o.or as u32).trailing_zeros() as i32, link as i32, 0);
                init.gpio_nv50 = true;
                let before = init.writes;
                match init.run_quiet(s as u32, false) {
                    Ok(()) => print!("    walks to its end"),
                    Err(e) => print!("    can't be followed: {}", e),
                }
                r.regs.borrow_mut().clear();
                match init.run_quiet(s as u32, true) {
                    Ok(()) => println!("; runs: {} writes, {} skipped", init.writes - before, init.skipped),
                    Err(e) => println!("; run stopped: {}", e),
                }
            }
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    // nvtest edid <file>: every timing a monitor's EDID offers (Theos saves them as
    // NVEDID<n>.BIN and FWEDID.BIN on its stick: F12, then S).
    if a.get(1).map(|s| s.as_str()) == Some("edid") {
        let e = std::fs::read(a.get(2).expect("nvtest edid <file>")).unwrap();
        for t in edid::timings(&e) {
            println!("{}x{} at {} ({} kHz, total {}x{})", t.hact, t.vact, edid::hz_text(t.hz100()), t.clock_khz, t.htot, t.vtot);
        }
        return;
    }
    let Some(path) = a.get(1) else {
        eprintln!("usage: nvtest <vbios.rom> [run | hdmi | light], or nvtest edid <file>   (Theos saves a laptop's VBIOS as NVVBIOS.ROM on its stick: F12, then S)");
        std::process::exit(2);
    };
    let rom = std::fs::read(path).unwrap();
    match a.get(2).map(|s| s.as_str()) {
        Some("hdmi") => return hdmi(&rom),
        Some("light") => {
            light(&rom);
            let (bad, n) = unsafe { (BAD, CHECKS) };
            println!("{} checks, {} failed", n, bad);
            std::process::exit(if bad == 0 { 0 } else { 1 });
        }
        _ => {}
    }
    let run = a.get(2).is_some_and(|x| x == "run");
    let bios = Bios { b: &rom };
    let r = Bar0::plain();
    let mut init = Init::new(&r, &bios, None, None, -1, 0, -1);
    init.gpio_nv50 = true;
    let scripts = init.post_scripts();
    println!("{} start-up scripts: {:x?}", scripts.len(), scripts);
    let mut bad = 0;
    for s in scripts {
        match init.run_quiet(s, run) {
            Ok(()) => println!("script {:#06x}: ok ({} writes so far, {} skipped)", s, init.writes, init.skipped),
            Err(e) => {
                bad += 1;
                println!("script {:#06x}: {}", s, e)
            }
        }
    }
    println!("{} failed; DCB outputs {:?}", bad, bios.dcb_outputs().len());
    std::process::exit(if bad > 0 { 1 } else { 0 });
}
