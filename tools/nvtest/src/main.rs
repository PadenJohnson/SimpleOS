//! nvtest: Solon's driver for a laptop's second NVIDIA chip (src/nvidia/bios.rs and evo.rs)
//! on the host PC, against a pretend chip. It needs the chip's VBIOS, which isn't kept in
//! this repository (it's NVIDIA's): Solon saves the one it reads as NVVBIOS.ROM on its stick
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
    let Some(path) = a.get(1) else {
        eprintln!("usage: nvtest <vbios.rom> [run | hdmi | light]   (Solon saves a laptop's VBIOS as NVVBIOS.ROM on its stick: F12, then S)");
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
