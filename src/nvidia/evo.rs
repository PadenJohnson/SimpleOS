//! Lighting a monitor on a laptop's second NVIDIA chip: Fermi GF100 to GF108 (the NVS 5200M
//! in Dell's Latitude E6530 and its relations), whose display engine is the kind before
//! "nvdisplay" that nouveau calls gt215 (NVIDIA's "EVO"). Stage 3 of `optimus.rs`: once the
//! chip has been started from its VBIOS, its HDMI (or DVI) socket shows a test picture.
//!
//! What it takes, in nouveau's order (nvkm/engine/disp/nv50.c and gt215.c, dispnv50/core507d.c,
//! head507d.c, head827d.c and sor507d.c; MIT licence):
//!
//! 1. The display engine's own memory, in the chip's video memory (written through the BAR0
//!    window): a table of objects by name (RAMHT) and one object, a context DMA covering all
//!    of video memory, which the engine reads the picture through.
//! 2. The engine told what the chip has (its capabilities copied where it reads them) and
//!    where that memory is, then its core channel started, with its command buffer in video
//!    memory too (nouveau's `kms_vram_pushbuf`), written through the BAR0 window: the chip
//!    then never reads the computer's own memory. (On the Latitude E6530, 16 GiB, the engine
//!    given a buffer above 4 GiB in the computer's memory read some other page: it refused
//!    "method 0, value 0xffff8001", the top half of a kernel address.) A command that changes
//!    nothing is sent first, to see that the engine reads the buffer where it is; if it
//!    doesn't, the computer's memory below 4 GiB is tried, then anywhere.
//! 3. Commands: the output (SOR) to the head with the TMDS protocol, the head's timings and
//!    pixel clock, the picture's place, size and format; then UPDATE.
//! 4. The engine then stops three times for the driver ("supervisor" requests): at the second
//!    the head's pixel clock PLL is set (from the VBIOS's PLL limits, nouveau
//!    gf100_devinit_pll_set and gt215_pll_calc) and the output's VBIOS script for that clock
//!    run (its "IED" table), at the third the second of those scripts.
//!
//! 5. The picture: first a test picture, written into video memory through the BAR0 window;
//!    then BAR1, the computer's window onto video memory, made to show it (on Fermi it goes
//!    through the chip's page tables: an instance block, a page directory and one table of
//!    4 KiB pages, nouveau gf100_bar and gf100_vmm), checked with a pixel written through it
//!    and read back through BAR0, and the monitor handed to the desktop as its second screen.
//!
//! *Written from nouveau without the chip: every step says in the log how it went.* Not yet:
//! the monitor after deep sleep (the chip loses all of this), and its sound.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{fence, AtomicBool, Ordering::SeqCst};

use spin::Mutex;

use super::bios::{pll_calc, Bios, DcbOut, Init};
use super::{vram_read, vram_write, Bar0};
use crate::memory::Dma;

/// Where things go in video memory: the display engine's memory (64 KiB: the object table,
/// then objects), and the picture.
const INST: u64 = 0x0100_0000;
const FB: u64 = 0x0200_0000;
/// The context DMA over all of video memory (nouveau NV50_DISP_HANDLE_VRAM), and where it
/// is in the display engine's memory.
const VRAM_HANDLE: u32 = 0xf000_0001;
const VRAM_OBJ: u32 = 0x1000;
/// The object table: 512 entries of 8 bytes (nouveau nv50_disp_oneinit: 0x1000 bytes).
const RAMHT_BITS: u32 = 9;
/// BAR1's instance block, page directory (8192 entries of 128 MiB) and its first page table
/// (32768 pages of 4 KiB): nouveau gf100_vmm_desc_17_12.
const BAR1_INST: u64 = 0x0101_0000;
const BAR1_PD: u64 = 0x0102_0000;
const BAR1_PT: u64 = 0x0104_0000;
/// The core channel's command buffer (4 KiB), when it's kept in video memory.
const PUSH: u64 = 0x0108_0000;
/// The base channel's (head 0), when it's started.
const PUSH_BASE: u64 = 0x0108_2000;
/// The context DMA over the notifier (nouveau NV50_DISP_HANDLE_SYNCBUF), where it is in the
/// display engine's memory, and the notifier (4 KiB in video memory).
const SYNC_HANDLE: u32 = 0xf000_0000;
const SYNC_OBJ: u32 = 0x1020;
const NTFY: u64 = 0x0109_0000;

/// The monitor lit, as the desktop draws to it: its name, then the picture as the processor
/// sees it through BAR1 (address, width, height, bytes a row).
struct Shown {
    name: String,
    virt: u64,
    w: u32,
    h: u32,
    pitch: u32,
}

static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);
/// Lit since the desktop last looked.
static FRESH: AtomicBool = AtomicBool::new(false);

/// The monitor's picture, once lit and reachable through BAR1.
pub fn second_screen() -> Option<(u64, u32, u32, u32)> {
    SHOWN.lock().as_ref().map(|s| (s.virt, s.w, s.h, s.pitch))
}

pub fn second_name() -> Option<String> {
    SHOWN.lock().as_ref().map(|s| s.name.clone())
}

/// A monitor was lit since this was last asked (it's lit on another core, after the desktop
/// has started: the desktop spreads onto it).
pub fn take_fresh() -> bool {
    FRESH.swap(false, SeqCst)
}

/// A display mode.
#[derive(Clone, Copy, Debug)]
pub struct Mode {
    pub khz: u32,
    pub hdisplay: u32,
    pub hsync_start: u32,
    pub hsync_end: u32,
    pub htotal: u32,
    pub vdisplay: u32,
    pub vsync_start: u32,
    pub vsync_end: u32,
    pub vtotal: u32,
    pub nhsync: bool,
    pub nvsync: bool,
}

impl Mode {
    /// Refresh in 1/100 Hz.
    fn refresh(&self) -> u32 {
        (self.khz as u64 * 100_000 / (self.htotal as u64 * self.vtotal as u64).max(1)) as u32
    }
}

/// The most a single TMDS link carries (kHz): what these chips' HDMI sockets send.
const TMDS_MAX: u32 = 165_000;

/// The CTA-861 modes a monitor may list by number that are worth trying here.
fn cta(vic: u8) -> Option<Mode> {
    let m = |khz, h: [u32; 4], v: [u32; 4], pos: bool| Mode { khz, hdisplay: h[0], hsync_start: h[1], hsync_end: h[2], htotal: h[3], vdisplay: v[0], vsync_start: v[1], vsync_end: v[2], vtotal: v[3], nhsync: !pos, nvsync: !pos };
    Some(match vic {
        16 => m(148_500, [1920, 2008, 2052, 2200], [1080, 1084, 1089, 1125], true),
        4 => m(74_250, [1280, 1390, 1430, 1650], [720, 725, 730, 750], true),
        2 | 3 => m(27_000, [720, 736, 798, 858], [480, 489, 495, 525], false),
        _ => return None,
    })
}

/// The refresh rate Settings > Display asks for (hundredths of a hertz; 0: none).
pub static REFRESH: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// The mode to light the monitor in: at the refresh rate asked for, the biggest picture a
/// single TMDS link carries at the rate nearest it (from everything the monitor offers);
/// else 1080p or 720p if it lists them (CTA numbers), else its biggest detailed timing a
/// single TMDS link carries.
pub fn pick_mode(e: &[u8]) -> Option<Mode> {
    let want = REFRESH.load(SeqCst);
    if want != 0 {
        if let Some(t) = crate::edid::pick(e, want, None, |t| t.clock_khz <= TMDS_MAX) {
            return Some(Mode { khz: t.clock_khz, hdisplay: t.hact, hsync_start: t.hss, hsync_end: t.hse, htotal: t.htot, vdisplay: t.vact, vsync_start: t.vss, vsync_end: t.vse, vtotal: t.vtot, nhsync: !t.hpos, nvsync: !t.vpos });
        }
    }
    let mut vics = Vec::new();
    if e.len() >= 256 && e[128] == 2 {
        let end = 128 + (e[130] as usize).clamp(4, 127);
        let mut i = 132;
        while i < end {
            let (tag, len) = (e[i] >> 5, (e[i] & 31) as usize);
            if tag == 2 {
                vics.extend(e[i + 1..(i + 1 + len).min(end)].iter().map(|v| v & 0x7f));
            }
            i += 1 + len;
        }
    }
    for want in [16u8, 4] {
        if vics.contains(&want) {
            return cta(want);
        }
    }
    let mut best: Option<Mode> = None;
    let mut dtd = |d: &[u8]| {
        let khz = u16::from_le_bytes([d[0], d[1]]) as u32 * 10;
        if khz == 0 || khz > TMDS_MAX || d[17] & 0x80 != 0 {
            return;
        }
        let ha = d[2] as u32 | (d[4] as u32 >> 4) << 8;
        let hb = d[3] as u32 | (d[4] as u32 & 15) << 8;
        let va = d[5] as u32 | (d[7] as u32 >> 4) << 8;
        let vb = d[6] as u32 | (d[7] as u32 & 15) << 8;
        let hso = d[8] as u32 | ((d[11] as u32 >> 6) & 3) << 8;
        let hsw = d[9] as u32 | ((d[11] as u32 >> 4) & 3) << 8;
        let vso = (d[10] as u32 >> 4) | ((d[11] as u32 >> 2) & 3) << 4;
        let vsw = (d[10] as u32 & 15) | (d[11] as u32 & 3) << 4;
        let separate = d[17] & 0x18 == 0x18;
        let m = Mode { khz, hdisplay: ha, hsync_start: ha + hso, hsync_end: ha + hso + hsw, htotal: ha + hb, vdisplay: va, vsync_start: va + vso, vsync_end: va + vso + vsw, vtotal: va + vb, nhsync: separate && d[17] & 2 == 0, nvsync: separate && d[17] & 4 == 0 };
        if ha > 0 && va > 0 && best.is_none_or(|b| b.hdisplay * b.vdisplay < ha * va) {
            best = Some(m);
        }
    };
    if e.len() >= 128 {
        for k in 0..4 {
            dtd(&e[54 + k * 18..72 + k * 18]);
        }
    }
    best.or_else(|| vics.iter().find_map(|&v| cta(v)))
}

/// The object table's slot for a name (nouveau nvkm_ramht_hash, channel 0).
fn ramht_hash(handle: u32) -> u32 {
    let mut hash = 0;
    let mut h = handle;
    while h != 0 {
        hash ^= h & ((1 << RAMHT_BITS) - 1);
        h >>= RAMHT_BITS;
    }
    hash
}

/// Where the core channel's command buffer is kept.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Place {
    /// In video memory (`PUSH`), written through the BAR0 window.
    Vram,
    /// In the computer's memory below 4 GiB.
    HostLow,
    /// Anywhere in the computer's memory.
    Host,
}

impl Place {
    fn words(self) -> &'static str {
        match self {
            Place::Vram => "in video memory",
            Place::HostLow => "in the computer's memory below 4 GiB",
            Place::Host => "in the computer's memory",
        }
    }
}

/// What's done before each try of the mode set, in turn (each try keeps what the ones before
/// it did).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    /// The notifier given and the engine's capabilities read (nouveau core507d_caps_init).
    Caps,
    /// Both heads' cursor channels started.
    Cursors,
    /// Head 0's base channel allowed 32-bit pictures (nouveau head507d_base, as for a
    /// primary plane), though it shows none.
    Bounds,
    /// ...and the base channel started.
    Base,
    /// The older nouveau's own value for that (0x311, both heads).
    OldBounds,
}

const STEPS: [Step; 5] = [Step::Caps, Step::Cursors, Step::Bounds, Step::Base, Step::OldBounds];

impl Step {
    fn words(self) -> &'static str {
        match self {
            Step::Caps => "the capabilities read",
            Step::Cursors => "the cursor channels started",
            Step::Bounds => "the base channel allowed",
            Step::Base => "the base channel started",
            Step::OldBounds => "the older nouveau's bounds",
        }
    }
}

/// The core channel and its command buffer (nouveau nv50_disp_core / nv50_dmac).
struct Core {
    place: Place,
    /// The buffer, when it's in the computer's memory.
    host: Option<Dma>,
    /// Everything queued since the channel started (the buffer's contents from its start).
    words: Vec<u32>,
    /// How many of those have been written to the buffer.
    sent: usize,
}

impl Core {
    /// Where the engine is told the commands end (bytes from the buffer's start).
    fn put(&self) -> u32 {
        (self.words.len() * 4) as u32
    }

    /// Queue a method and its values (one header, incrementing methods).
    fn mthd(&mut self, m: u32, data: &[u32]) -> Result<(), String> {
        // (EVO can't use the last 12 words of a buffer: nouveau nv50_dmac_create.)
        if self.words.len() + 1 + data.len() > 0x1000 / 4 - 13 {
            return Err(String::from("too many commands for the core channel's buffer"));
        }
        self.words.push((data.len() as u32) << 18 | m);
        self.words.extend_from_slice(data);
        Ok(())
    }

    /// What's queued written to the buffer, and the engine told (nouveau nv50_dmac_kick:
    /// with the buffer in video memory, the writes flushed right through first).
    fn kick(&mut self, r: &Bar0) {
        let new = &self.words[self.sent..];
        match &self.host {
            Some(d) => {
                let p = d.ptr::<u32>();
                for (k, &w) in new.iter().enumerate() {
                    unsafe { core::ptr::write_volatile(p.add(self.sent + k), w) };
                }
                fence(SeqCst);
            }
            None => {
                vram_write(r, PUSH + self.sent as u64 * 4, new);
                flush(r);
            }
        }
        self.sent = self.words.len();
        r.wr(0x640000, self.put());
    }
}

/// Writes to video memory flushed right through (nouveau g84_bar_flush).
fn flush(r: &Bar0) {
    r.wr(0x070000, 1);
    super::poll_ms(r, 100_000_000, 2000, |r| r.rd(0x070000) & 2 == 0);
}

/// The output being lit, and how.
struct Light<'a, 'b> {
    r: &'a Bar0,
    bios: &'a Bios<'b>,
    o: DcbOut,
    head: u32,
    sor: u32,
    /// Sub-link: 1 = A, 2 = B.
    link: u32,
    /// The protocol as the engine numbers it (1: one TMDS link on A, 2: on B).
    proto: u8,
    mode: Mode,
    edid: &'a [u8],
}

/// Light the monitor on the chip's TMDS output `o` (HDMI or DVI) with a test picture. The
/// chip must have been started from its VBIOS (`optimus::start`). Ok: what was lit.
pub fn light(r: &Bar0, rom: &[u8], o: DcbOut, edid: &[u8]) -> Result<String, String> {
    let bios = Bios { b: rom };
    let mode = pick_mode(edid).ok_or_else(|| String::from("the monitor lists no mode a single TMDS link carries"))?;
    let head = (o.heads as u32).trailing_zeros().min(1);
    let sor = (o.or as u32).trailing_zeros();
    let link = if o.link == 2 { 2 } else { 1 };
    let proto = link as u8;
    kprintln!(
        "nvidia: lighting output entry {} (TMDS on output resource {}, link {}) on head {}: {}x{} at {}.{:02} Hz, {} kHz",
        o.index,
        sor,
        if link == 1 { "A" } else { "B" },
        head,
        mode.hdisplay,
        mode.vdisplay,
        mode.refresh() / 100,
        mode.refresh() % 100,
        mode.khz
    );
    let l = Light { r, bios: &bios, o, head, sor, link, proto, mode, edid };
    l.run()
}

impl Light<'_, '_> {
    fn run(&self) -> Result<String, String> {
        let r = self.r;
        // The display engine's clock and reset (PMC_ENABLE bit 26 on Fermi: nouveau
        // gf100_mc_reset).
        let pmc = r.rd(0x000200);
        if pmc & 0x0400_0000 == 0 {
            r.mask(0x000200, 0x0400_0000, 0x0400_0000);
            kprintln!("nvidia:   the display engine was switched off in PMC ({:#x}): on ({:#x})", pmc, r.rd(0x000200));
        }
        // Video memory: enough of it, and keeping what's written.
        let mib = r.rd(0x022438).max(1) as u64 * r.rd(0x10f20c) as u64;
        let pitch = self.mode.hdisplay.div_ceil(64) * 64 * 4;
        let fb_bytes = pitch as u64 * self.mode.vdisplay as u64;
        if mib << 20 < FB + fb_bytes {
            return Err(format!("not enough video memory ({} MiB)", mib));
        }
        let probe = [0x5017_0001u32, 0xa5a5_5a5a, 0x0123_4567, 0xfedc_ba98];
        vram_write(r, INST, &probe);
        let back = vram_read(r, INST, 16);
        let got: Vec<u32> = back.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        if got != probe {
            return Err(format!("video memory doesn't keep what's written through the BAR0 window (wrote {:x?}, read {:x?})", probe, got));
        }
        kprintln!("nvidia:   video memory: {} MiB, written and read back through the BAR0 window", mib);
        // The picture first, so the monitor shows it the moment it lights.
        let t0 = crate::cpu::now_us();
        let info = format!("HDMI, {}x{} at {}.{:02} Hz, NVIDIA chipset {:#x}", self.mode.hdisplay, self.mode.vdisplay, self.mode.refresh() / 100, self.mode.refresh() % 100, r.rd(0) >> 20 & 0x1ff);
        let pic = test_picture(self.mode.hdisplay, self.mode.vdisplay, &info);
        for y in 0..self.mode.vdisplay as usize {
            let row = &pic.px[y * self.mode.hdisplay as usize..(y + 1) * self.mode.hdisplay as usize];
            vram_write(r, FB + y as u64 * pitch as u64, row);
        }
        kprintln!("nvidia:   test picture written to video memory ({} KiB in {} ms)", fb_bytes / 1024, (crate::cpu::now_us() - t0) / 1000);
        // The display engine's memory: the object table, and the context DMA over all of
        // video memory, as nouveau makes the one a picture is shown from on these chips
        // (nv50_wndw_ctxdma_new with gf100 arguments: kind 0, a plain picture; privilege 0,
        // not "user"; gf100_dmaobj_bind: DMA_IN_MEMORY, video memory, read and write; then
        // limit, start, their high bits, 0, and the last word 0). (The laptop's engine refused
        // the update as "invalid state" with privilege 1 and 0x20000 last, the defaults for an
        // object made without arguments.)
        vram_write(r, INST, &[0u32; 0x2000 / 4]);
        let limit = (mib << 20) - 1;
        vram_write(r, INST + VRAM_OBJ as u64, &[0x0009_003d, limit as u32, 0, ((limit >> 32) as u32) << 24, 0, 0]);
        let slot = ramht_hash(VRAM_HANDLE);
        // (The entry: the name, then where the object is, in 16-byte units from bit 14:
        // nouveau nv50_disp_dmac_bind, channel 0.)
        vram_write(r, INST + slot as u64 * 8, &[VRAM_HANDLE, VRAM_OBJ << 10]);
        let check = vram_read(r, INST + slot as u64 * 8, 8);
        kprintln!("nvidia:   display memory at {:#x}: object table slot {:#x} = {:02x?}", INST, slot, &check[..]);
        // The notifier's context DMA, as nouveau makes it (kmsSyncCtxDma: no arguments, so
        // "user" privilege and 0x20000 last), for the engine to say what it can do.
        let nl = NTFY + 0xfff;
        vram_write(r, INST + SYNC_OBJ as u64, &[0x0019_003d, nl as u32, NTFY as u32, ((nl >> 32) as u32) << 24 | (NTFY >> 32) as u32, 0, 0x0002_0000]);
        vram_write(r, INST + ramht_hash(SYNC_HANDLE) as u64 * 8, &[SYNC_HANDLE, SYNC_OBJ << 10]);
        vram_write(r, NTFY, &[0u32; 0x1000 / 4]);
        self.init()?;
        // The core channel, with its command buffer where the engine reads it right.
        let mut core = None;
        for place in [Place::Vram, Place::HostLow, Place::Host] {
            match self.core_start(place).and_then(|mut c| self.probe(&mut c).map(|_| c)) {
                Ok(c) => {
                    kprintln!("nvidia:   the engine reads its commands {}", place.words());
                    core = Some(c);
                    break;
                }
                Err(e) => kprintln!("nvidia:   command buffer {}: {}", place.words(), e),
            }
        }
        let Some(mut core) = core else {
            self.core_stop();
            return Err(String::from("the display engine reads its commands from nowhere Theos can put them"));
        };
        // The mode set. Refused as "invalid state" (as the Latitude E6530's engine did on 6
        // and 7 December, with nouveau's own values), it's tried again with one more of the
        // things nouveau (and the older nouveau before it) does first, in turn, so that one
        // try on the laptop tells which the engine wants.
        let mut bounds = 0;
        let mut lit = false;
        let mut codes = Vec::new();
        for (k, step) in STEPS.iter().enumerate() {
            match step {
                Step::Caps => self.caps(&mut core)?,
                Step::Cursors => self.cursors(),
                Step::Bounds => bounds = 0x301,
                Step::Base => self.base(),
                Step::OldBounds => bounds = 0x311,
            }
            let from = core.put();
            self.commands(&mut core, pitch, bounds)?;
            core.kick(r);
            kprintln!("nvidia:   {} bytes of commands sent to the core channel (with {})", core.put() - from, STEPS[..=k].iter().map(|s| s.words()).collect::<Vec<_>>().join(", "));
            match self.supervise(&core)? {
                None => {
                    lit = true;
                    break;
                }
                Some(code) => codes.push(format!("{:#04x}", code)),
            }
        }
        if !lit {
            return Err(format!("the display engine refused every update as invalid state (codes {}; tried {})", codes.join(", "), STEPS.iter().map(|s| s.words()).collect::<Vec<_>>().join(", then ")));
        }
        let soff = self.sor * 0x800;
        kprintln!(
            "nvidia:   lit: SOR {} power {:#x}, state {:#x}, control {:#x}; head {} pixel clock {:#x}",
            self.sor,
            r.rd(0x61c004 + soff),
            r.rd(0x61c030 + soff),
            r.rd(0x610794 + self.sor * 8 + 4),
            self.head,
            r.rd(0x610ad0 + self.head * 0x540 + 4)
        );
        let what = format!("{}x{} at {}.{:02} Hz", self.mode.hdisplay, self.mode.vdisplay, self.mode.refresh() / 100, self.mode.refresh() % 100);
        // The desktop on it, through BAR1.
        match self.bar1(fb_bytes) {
            Ok(virt) => {
                let name = super::parse_edid(self.edid).0.unwrap_or_else(|| String::from("HDMI monitor"));
                *SHOWN.lock() = Some(Shown { name, virt, w: self.mode.hdisplay, h: self.mode.vdisplay, pitch });
                FRESH.store(true, SeqCst);
                Ok(format!("{}, and the desktop can draw to it through BAR1", what))
            }
            Err(e) => {
                kprintln!("nvidia:   BAR1: {}", e);
                Ok(format!("{} with a test picture (the desktop can't reach it: {})", what, e))
            }
        }
    }

    /// BAR1 made to show the picture (nouveau gf100_bar_bar1_init over a gf100 VMM): the
    /// picture's pages from BAR1's start, the chip's TLB flushed, then checked with a pixel.
    /// Ok: where the processor sees it.
    fn bar1(&self, bytes: u64) -> Result<u64, String> {
        let r = self.r;
        let dev = crate::pci::scan().into_iter().find(|d| d.vendor == 0x10de && d.class == 0x03).ok_or_else(|| String::from("the chip isn't on the PCI bus"))?;
        let (base, size) = dev.bar(1).ok_or_else(|| String::from("the chip has no BAR1"))?;
        if base == 0 || size < bytes {
            return Err(format!("BAR1 is too small or missing ({:#x}, {} MiB)", base, size >> 20));
        }
        vram_write(r, BAR1_INST, &[0u32; 0x1000 / 4]);
        vram_write(r, BAR1_PD, &[0u32; 0x10000 / 4]);
        vram_write(r, BAR1_PT, &[0u32; 0x40000 / 4]);
        // The directory's first entry: a table of small pages, in video memory.
        let pde = 1u64 << 32 | BAR1_PT << 24;
        vram_write(r, BAR1_PD, &[pde as u32, (pde >> 32) as u32]);
        // A page a 4 KiB: video memory, valid.
        let ptes: Vec<u32> = (0..bytes.div_ceil(4096)).flat_map(|k| { let pte = (FB + k * 4096) >> 8 | 1; [pte as u32, (pte >> 32) as u32] }).collect();
        vram_write(r, BAR1_PT, &ptes);
        // The instance block: where the directory is, and how far BAR1 goes.
        let limit = size - 1;
        vram_write(r, BAR1_INST + 0x200, &[BAR1_PD as u32, (BAR1_PD >> 32) as u32, limit as u32, (limit >> 32) as u32]);
        // The chip's TLBs (nouveau gf100_vmm_invalidate: all pages, the hub only).
        super::poll_ms(r, 100_000_000, 2000, |r| r.rd(0x100c80) & 0x00ff_0000 != 0);
        r.wr(0x100cb8, ((BAR1_PD >> 12) << 4) as u32);
        r.wr(0x100cbc, 0x8000_0005);
        let flushed = super::poll_ms(r, 100_000_000, 2000, |r| r.rd(0x100c80) & 0x8000 != 0);
        r.wr(0x001704, 0x8000_0000 | (BAR1_INST >> 12) as u32);
        for _ in 0..2 {
            r.wr(0x070000, 1);
            super::poll_ms(r, 100_000_000, 2000, |r| r.rd(0x070000) & 2 == 0);
        }
        let virt = crate::mmio::map_wc(base, bytes.next_multiple_of(4096));
        // A pixel through BAR1, read back through BAR0.
        let at = 64u64;
        let old = unsafe { core::ptr::read_volatile((virt + at) as *const u32) };
        unsafe { core::ptr::write_volatile((virt + at) as *mut u32, 0x5a17_0b17) };
        crate::cpu::write_fence();
        r.wr(0x070000, 1);
        super::poll_ms(r, 100_000_000, 2000, |r| r.rd(0x070000) & 2 == 0);
        let b = vram_read(r, FB + at, 4);
        let back = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        unsafe { core::ptr::write_volatile((virt + at) as *mut u32, old) };
        crate::cpu::write_fence();
        kprintln!("nvidia:   BAR1 at {:#x} ({} MiB): TLB flush {}, a pixel written through it reads back {:#x} (read through it before: {:#x})", base, size >> 20, if flushed { "done" } else { "not confirmed" }, back, old);
        if back != 0x5a17_0b17 {
            return Err(format!("what's written through it doesn't reach video memory (read back {:#x})", back));
        }
        Ok(virt)
    }

    /// nouveau nv50_disp_init: the capabilities where the engine reads them, the display
    /// taken from the VBIOS, the engine's memory, and only supervisor interrupts.
    fn init(&self) -> Result<(), String> {
        let r = self.r;
        r.wr(0x610184, r.rd(0x614004));
        for h in 0..2 {
            for k in 0..4 {
                r.wr(0x610190 + h * 0x10 + k * 4, r.rd(0x616100 + h * 0x800 + k * 4));
            }
        }
        for i in 0..3 {
            r.wr(0x6101d0 + i * 4, r.rd(0x61a000 + i * 0x800));
        }
        for i in 0..4 {
            r.wr(0x6101e0 + i * 4, r.rd(0x61c000 + i * 0x800));
        }
        for i in 0..3 {
            r.wr(0x6101f0 + i * 4, r.rd(0x61e000 + i * 0x800));
        }
        if r.rd(0x610024) & 0x100 != 0 {
            r.wr(0x610024, 0x100);
            r.mask(0x6194e8, 1, 0);
            if !super::poll_ms(r, 100_000_000, 2000, |r| r.rd(0x6194e8) & 2 == 0) {
                return Err(format!("the display wouldn't leave the VBIOS ({:#x})", r.rd(0x6194e8)));
            }
            kprintln!("nvidia:   display taken over from the VBIOS");
        }
        r.wr(0x610010, (INST >> 8) as u32 | 9);
        r.wr(0x61002c, 0x370);
        r.wr(0x610028, 0);
        kprintln!("nvidia:   display engine: capabilities {:#x}, memory at {:#x} ({:#x})", r.rd(0x610184), INST, r.rd(0x610010));
        Ok(())
    }

    /// The core channel stopped (nouveau nv50_disp_core_fini).
    fn core_stop(&self) {
        let r = self.r;
        r.mask(0x610200, 0x10, 0);
        r.mask(0x610200, 0x3, 0);
        if !super::poll_ms(r, 100_000_000, 2000, |r| r.rd(0x610200) & 0x001e_0000 == 0) {
            kprintln!("nvidia:   the core channel didn't stop ({:#x})", r.rd(0x610200));
        }
    }

    /// nouveau nv50_disp_core_init, with the command buffer at `place` (nv50_disp_dmac_push:
    /// its address in 256-byte units, and 1 for video memory or 3 for the computer's).
    fn core_start(&self, place: Place) -> Result<Core, String> {
        let r = self.r;
        // (A channel running from an earlier try: stopped first.)
        if r.rd(0x610200) & 0x13 != 0 {
            self.core_stop();
        }
        let (host, phys, target) = match place {
            Place::Vram => {
                vram_write(r, PUSH, &[0u32; 0x1000 / 4]);
                flush(r);
                (None, PUSH, 1)
            }
            Place::HostLow => {
                let d = Dma::below_4g(0x1000, 0x1000).ok_or_else(|| String::from("no room below 4 GiB"))?;
                let p = d.phys();
                (Some(d), p, 3)
            }
            Place::Host => {
                let d = Dma::new(0x1000, 0x1000);
                let p = d.phys();
                (Some(d), p, 3)
            }
        };
        if phys >= 1 << 40 {
            return Err(format!("the command buffer is out of the chip's reach ({:#x})", phys));
        }
        let before = r.rd(0x610200);
        if before & 0x009f_0000 == 0x0002_0000 {
            r.mask(0x610200, 0x0080_0000, 0x0080_0000);
        }
        if r.rd(0x610200) & 0x003f_0000 == 0x0003_0000 {
            r.mask(0x610200, 0x0060_0000, 0x0060_0000);
        }
        r.wr(0x610204, (phys >> 8) as u32 | target);
        r.wr(0x610208, 0x0001_0000);
        r.wr(0x61020c, 0);
        r.mask(0x610200, 0x10, 0x10);
        r.wr(0x640000, 0);
        r.wr(0x610200, 0x0100_0013);
        let ok = super::poll_ms(r, 100_000_000, 2000, |r| r.rd(0x610200) & 0x8000_0000 == 0);
        kprintln!("nvidia:   core channel {} (state {:#x}, before {:#x}; buffer at {:#x})", if ok { "started" } else { "didn't start" }, r.rd(0x610200), before, phys);
        if !ok {
            return Err(format!("the core channel didn't start ({:#x})", r.rd(0x610200)));
        }
        Ok(Core { place, host, words: Vec::new(), sent: 0 })
    }

    /// A command that changes nothing (no notifier), to see that the engine reads the
    /// buffer where it is: it must take it without complaint.
    fn probe(&self, c: &mut Core) -> Result<(), String> {
        let r = self.r;
        // (A complaint left from an earlier try.)
        if r.rd(0x610020) & 0x0001_0000 != 0 {
            r.wr(0x610020, 0x0001_0000);
            r.wr(0x610080, 0x9000_0000);
        }
        c.mthd(0x0084, &[0])?;
        c.kick(r);
        let t0 = crate::cpu::now_us();
        loop {
            if r.rd(0x610020) & 0x0001_0000 != 0 {
                let (addr, data) = (r.rd(0x610080), r.rd(0x610084));
                r.wr(0x610020, 0x0001_0000);
                r.wr(0x610080, 0x9000_0000);
                return Err(format!(
                    "the engine read something else there (it refused method {:#06x} with value {:#x}, error type {}; it had read {} of {} bytes)",
                    addr & 0xffc,
                    data,
                    (addr >> 12) & 7,
                    r.rd(0x640004),
                    c.put()
                ));
            }
            if r.rd(0x640004) == c.put() {
                return Ok(());
            }
            if crate::cpu::now_us() - t0 > 300_000 {
                return Err(format!("the engine didn't read it (it had read {} of {} bytes; channel {:#x})", r.rd(0x640004), c.put(), r.rd(0x610200)));
            }
            core::hint::spin_loop();
        }
    }

    /// nouveau core507d_init and core507d_caps_init: the notifier's context DMA, then the
    /// engine asked what it can do (GET_CAPABILITIES), written into the notifier.
    fn caps(&self, c: &mut Core) -> Result<(), String> {
        let r = self.r;
        vram_write(r, NTFY, &[0u32; 0x200 / 4]);
        flush(r);
        c.mthd(0x0088, &[SYNC_HANDLE])?;
        c.mthd(0x0084, &[1 << 31])?; // write, at the notifier's start, notify
        c.mthd(0x008c, &[0])?;
        c.mthd(0x0084, &[0])?;
        c.kick(r);
        let t0 = crate::cpu::now_us();
        let mut refused = Vec::new();
        let done = loop {
            if r.rd(0x610020) & 0x0001_0000 != 0 {
                let (addr, data) = (r.rd(0x610080), r.rd(0x610084));
                r.wr(0x610020, 0x0001_0000);
                r.wr(0x610080, 0x9000_0000);
                refused.push(format!("method {:#06x} value {:#x} type {} code {:#04x}", addr & 0xffc, data, (addr >> 12) & 7, (addr >> 16) & 0xff));
            }
            let w = vram_read(r, NTFY + 4, 4);
            if w[0] & 1 != 0 {
                break true;
            }
            if crate::cpu::now_us() - t0 > 200_000 {
                break false;
            }
            core::hint::spin_loop();
        };
        let b = vram_read(r, NTFY, 0x40);
        let words: Vec<String> = b.chunks_exact(4).map(|c| format!("{:x}", u32::from_le_bytes([c[0], c[1], c[2], c[3]]))).collect();
        kprintln!(
            "nvidia:   the engine {} what it can do (notifier: {}){}",
            if done { "said" } else { "didn't say" },
            words.join(" "),
            if refused.is_empty() { String::new() } else { format!("; refused: {}", refused.join("; ")) }
        );
        Ok(())
    }

    /// Both heads' cursor channels started, as nouveau starts them whether a cursor shows
    /// or not (nv50_disp_pioc_init, channels 7 and 8; the older nouveau did it in its
    /// display init).
    fn cursors(&self) {
        let r = self.r;
        for ctrl in [7u32, 8] {
            let a = 0x610200 + ctrl * 0x10;
            let before = r.rd(a);
            r.wr(a, 0x2000);
            super::poll_ms(r, 100_000_000, 200, |r| r.rd(a) & 0x0003_0000 == 0);
            r.wr(a, 1);
            let ok = super::poll_ms(r, 100_000_000, 200, |r| r.rd(a) & 0x0003_0000 == 0x0001_0000);
            kprintln!("nvidia:   cursor channel {} {} ({:#x}, before {:#x})", ctrl - 7, if ok { "started" } else { "didn't start" }, r.rd(a), before);
        }
    }

    /// Head 0's base channel started, with an empty command buffer in video memory
    /// (nouveau nv50_disp_dmac_init, channel 1; the older nouveau started both heads'
    /// "sync" channels before its first mode set).
    fn base(&self) {
        let r = self.r;
        let ctrl = 1u32;
        vram_write(r, PUSH_BASE, &[0u32; 0x1000 / 4]);
        flush(r);
        let before = r.rd(0x610200 + ctrl * 0x10);
        r.wr(0x610204 + ctrl * 0x10, (PUSH_BASE >> 8) as u32 | 1);
        r.wr(0x610208 + ctrl * 0x10, 0x0001_0000);
        r.wr(0x61020c + ctrl * 0x10, ctrl);
        r.mask(0x610200 + ctrl * 0x10, 0x10, 0x10);
        r.wr(0x640000 + ctrl * 0x1000, 0);
        r.wr(0x610200 + ctrl * 0x10, 0x13);
        let ok = super::poll_ms(r, 100_000_000, 2000, |r| r.rd(0x610200 + ctrl * 0x10) & 0x8000_0000 == 0);
        kprintln!("nvidia:   base channel {} ({:#x}, before {:#x})", if ok { "started" } else { "didn't start" }, r.rd(0x610200 + ctrl * 0x10), before);
    }

    /// The mode set, as nouveau's core507d/head507d/head827d/sor507d send it. `bounds`: what
    /// head 0's base channel may show (0: nothing).
    fn commands(&self, c: &mut Core, pitch: u32, bounds: u32) -> Result<(), String> {
        let m = &self.mode;
        let h = self.head * 0x400;
        // The output: owned by the head, one TMDS link, the sync polarities; the pixel depth
        // left at its default, as nouveau leaves it for TMDS (nv50_sor_atomic_enable).
        let ctrl = (1 << self.head) | (self.proto as u32) << 8 | (m.nhsync as u32) << 12 | (m.nvsync as u32) << 13;
        c.mthd(0x0600 + self.sor * 0x40, &[ctrl])?;
        // Timings, as nouveau nv50_head_atomic_check_mode works them out: from one pixel into
        // the sync pulse.
        let hsynce = m.hsync_end - m.hsync_start - 1;
        let hblanke = m.htotal - m.hsync_start - 1;
        let hblanks = hblanke + m.hdisplay;
        let vsynce = m.vsync_end - m.vsync_start - 1;
        let vblanke = m.vtotal - m.vsync_start - 1;
        let vblanks = vblanke + m.vdisplay;
        let blankus = ((m.vtotal - m.vdisplay - 2) * m.htotal) as u64 * 1000 / m.khz.max(1) as u64;
        c.mthd(0x0804 + h, &[m.khz | 2 << 22, 0])?; // pixel clock (custom), progressive
        c.mthd(0x0810 + h, &[0, m.htotal | m.vtotal << 16, hsynce | vsynce << 16, hblanke | vblanke << 16, hblanks | vblanks << 16, 1, blankus as u32])?;
        c.mthd(0x082c + h, &[0])?; // default colour: black
        // No colour table, cursor, dithering; colours as they are; no scaling.
        c.mthd(0x0840 + h, &[0])?;
        c.mthd(0x085c + h, &[0])?;
        c.mthd(0x0880 + h, &[1 << 24 | 1 << 26])?;
        c.mthd(0x089c + h, &[0])?;
        // Dither off, scaler 1 tap; colours RGB at nouveau's ordinary saturation (cosine 1024
        // of 2047: its "colour vibrance" 150, nv50_head_atomic_check_procamp).
        c.mthd(0x08a0 + h, &[0, 0, 0x400 << 8])?;
        c.mthd(0x08c8 + h, &[m.hdisplay | m.vdisplay << 16])?;
        c.mthd(0x08d8 + h, &[m.hdisplay | m.vdisplay << 16, m.hdisplay | m.vdisplay << 16])?;
        // No overlay; the core channel's own surface is the picture (the base channel, if
        // allowed, shows nothing over it).
        c.mthd(0x0900 + h, &[bounds, 1 << 8])?;
        if bounds == 0x311 {
            // (As the older nouveau did, for both heads.)
            c.mthd(0x0900 + (self.head ^ 1) * 0x400, &[bounds])?;
        }
        c.mthd(0x0860 + h, &[(FB >> 8) as u32])?;
        // Size; pitch layout and the pitch in 256-byte units; A8R8G8B8; the context DMA.
        c.mthd(0x0868 + h, &[m.hdisplay | m.vdisplay << 16, 1 << 20 | (pitch >> 8) << 8, 0xcf << 8, VRAM_HANDLE])?;
        c.mthd(0x08c0 + h, &[0])?;
        c.mthd(0x0080, &[0])?; // UPDATE
        Ok(())
    }

    /// Answer the engine's supervisor requests until the update is done (nouveau
    /// nv50_disp_intr and nv50_disp_super, polled).
    /// Ok(None): done; Ok(Some(code)): the update itself refused as "invalid state" (nothing
    /// more will happen for it).
    fn supervise(&self, c: &Core) -> Result<Option<u32>, String> {
        let r = self.r;
        let t0 = crate::cpu::now_us();
        let mut seen = 0u32;
        // Commands the engine refused: each is said and passed over (the engine goes on with
        // the next), so one try tells every one of them, and the rest may still light it.
        let mut refused = 0u32;
        loop {
            let intr0 = r.rd(0x610020);
            if intr0 & 0x001f_0000 != 0 {
                let chid = (intr0 & 0x001f_0000).trailing_zeros() - 16;
                let (addr, data) = (r.rd(0x610080 + chid * 8), r.rd(0x610084 + chid * 8));
                r.wr(0x610020, 0x0001_0000 << chid);
                r.wr(0x610080 + chid * 8, 0x9000_0000);
                refused += 1;
                kprintln!(
                    "nvidia:   the display engine refused a command: channel {}, method {:#06x}, value {:#x}, error type {} code {:#04x} (1 command buffer, 3 reserved method, 4 invalid argument, 5 invalid state, 7 unknown object); it had read {} of {} bytes",
                    chid,
                    addr & 0xffc,
                    data,
                    (addr >> 12) & 7,
                    (addr >> 16) & 0xff,
                    r.rd(0x640004),
                    c.put()
                );
                if chid == 0 && addr & 0xffc == 0x0080 && (addr >> 12) & 7 == 5 {
                    return Ok(Some((addr >> 16) & 0xff));
                }
                if refused >= 12 {
                    return Err(format!("the display engine refused {} commands", refused));
                }
                continue;
            }
            let intr1 = r.rd(0x610024);
            let pending = intr1 & 0x70;
            if pending != 0 {
                r.wr(0x610024, pending);
                let sup = r.rd(0x610030);
                kprintln!("nvidia:   supervisor {} ({:#x})", pending.trailing_zeros() - 3, sup);
                self.super_step(pending, sup)?;
                r.wr(0x610030, 0x8000_0000);
                seen |= pending;
            }
            let get = r.rd(0x640004);
            if seen & 0x40 != 0 && get == c.put() {
                if refused > 0 {
                    kprintln!("nvidia:   the mode change finished, with {} command(s) refused", refused);
                }
                return Ok(None);
            }
            if crate::cpu::now_us() - t0 > 3_000_000 {
                return Err(format!(
                    "the display engine didn't finish the mode change (supervisor steps seen {:#x}, {} command(s) refused; interrupts {:#x} {:#x}, core channel {:#x}, read {:#x} of {:#x}, commands {})",
                    seen,
                    refused,
                    intr0,
                    intr1,
                    r.rd(0x610200),
                    get,
                    c.put(),
                    c.place.words()
                ));
            }
            core::hint::spin_loop();
        }
    }

    /// One supervisor step, for our head (nouveau nv50_disp_super_1_0 to _3_0).
    fn super_step(&self, pending: u32, sup: u32) -> Result<(), String> {
        let r = self.r;
        let h = self.head;
        // What the engine has armed on the head and what's asked (nouveau g94_sor_state:
        // asked at +0, armed at +4).
        let asked = r.rd(0x610794 + self.sor * 8);
        let armed = r.rd(0x610794 + self.sor * 8 + 4);
        let khz = r.rd(0x610ad0 + h * 0x540) & 0x003f_ffff;
        if pending & 0x10 != 0 {
            kprintln!("nvidia:     1: SOR {} asked {:#x}, armed {:#x}; head {} asked {} kHz", self.sor, asked, armed, h, khz);
        } else if pending & 0x20 != 0 {
            if sup & (0x200 << h) != 0 {
                self.pll(if khz != 0 { khz } else { self.mode.khz })?;
            }
            if sup & (0x80 << h) != 0 && asked & (1 << h) != 0 {
                self.ied_on(0, if khz != 0 { khz } else { self.mode.khz }, "OnInt2")?;
                // The head's clock divider (0 for an SOR: nouveau g94_sor_state leaves it so)
                // and the output's (single link).
                r.mask(0x614200 + h * 0x800, 0xf, 0);
                r.mask(0x614300 + self.sor * 0x800, 0x707, 0);
            }
        } else if pending & 0x40 != 0 && sup & (0x80 << h) != 0 && asked & (1 << h) != 0 {
            self.ied_on(1, if khz != 0 { khz } else { self.mode.khz }, "OnInt3")?;
        }
        Ok(())
    }

    /// The head's pixel clock (nouveau gf100_devinit_pll_set).
    fn pll(&self, khz: u32) -> Result<(), String> {
        let info = self.bios.pll(0x80 + self.head as u8).ok_or_else(|| String::from("no pixel clock limits in the VBIOS"))?;
        let (n, f, m, p) = pll_calc(&info, khz).ok_or_else(|| format!("no PLL setting for {} kHz", khz))?;
        let r = self.r;
        r.mask(info.reg + 0x0c, 0, 0x100);
        r.wr(info.reg + 0x04, p << 16 | n << 8 | m);
        r.wr(info.reg + 0x10, f << 16);
        kprintln!("nvidia:     pixel clock {} kHz: PLL at {:#x}: N {} (+{}/8192), M {}, P {} (reference {} kHz)", khz, info.reg, n, f, m, p, info.refclk);
        Ok(())
    }

    /// Run the output's VBIOS script for the pixel clock (nouveau nv50_disp_super_ied_on):
    /// its display table entry for this head, link and output resource, the entry's settings
    /// for the protocol, the script for the clock.
    fn ied_on(&self, id: usize, khz: u32, what: &str) -> Result<(), String> {
        let o = &self.o;
        let mask = (0x100 << self.head) | (self.link.trailing_zeros() + 1) << 6 | o.or as u32;
        let Some(iedt) = self.bios.outp_match(o.hasht, mask as u16) else {
            kprintln!("nvidia:     no display table entry for {:#06x}:{:#06x}", o.hasht, mask);
            return Ok(());
        };
        let Some(clk) = self.bios.ocfg_match(&iedt, self.proto, 0) else {
            kprintln!("nvidia:     no settings for protocol {} in the display table entry", self.proto);
            return Ok(());
        };
        let script = self.bios.oclk_match(clk[id], khz);
        if script == 0 {
            kprintln!("nvidia:     no {} script for {} kHz", what, khz);
            return Ok(());
        }
        let mut init = Init::new(self.r, self.bios, Some(*o), None, self.sor as i32, self.link as i32, self.head as i32);
        init.gpio_nv50 = true;
        init.run(script, what)
    }
}

/// The test picture: Theos's name, what's lit, colour bars and a grey ramp.
fn test_picture(w: u32, h: u32, info: &str) -> crate::gfx::Canvas {
    use crate::font::Face;
    use crate::gfx::{rgb, Canvas};
    let mut c = Canvas::new(w as usize, h as usize);
    let (wi, hi) = (w as i32, h as i32);
    c.gradient_v(0, 0, wi, hi, rgb(18, 32, 64), rgb(10, 90, 110));
    let b = 6;
    c.fill_rect(0, 0, wi, b, rgb(255, 255, 255));
    c.fill_rect(0, hi - b, wi, b, rgb(255, 255, 255));
    c.fill_rect(0, 0, b, hi, rgb(255, 255, 255));
    c.fill_rect(wi - b, 0, b, hi, rgb(255, 255, 255));
    let title = "Theos";
    let tpx = (hi / 6).clamp(48, 220) as u16;
    let tw = crate::font::width(title, Face::SansBold, tpx);
    c.text_face_wait((wi / 2 - tw / 2) * 64, hi / 3, title, Face::SansBold, tpx, rgb(255, 255, 255));
    let sub = "Your laptop's HDMI socket, lit by Theos's own driver for its NVIDIA chip";
    let spx = (hi / 26).clamp(16, 60) as u16;
    let sw = crate::font::width(sub, Face::Sans, spx);
    c.text_face_wait((wi / 2 - sw / 2) * 64, hi / 3 + spx as i32 * 2, sub, Face::Sans, spx, rgb(220, 235, 245));
    let ipx = (hi / 40).clamp(14, 40) as u16;
    let iw = crate::font::width(info, Face::Sans, ipx);
    c.text_face_wait((wi / 2 - iw / 2) * 64, hi / 3 + spx as i32 * 2 + ipx as i32 * 3, info, Face::Sans, ipx, rgb(170, 200, 215));
    let bars = [rgb(255, 255, 255), rgb(255, 255, 0), rgb(0, 255, 255), rgb(0, 255, 0), rgb(255, 0, 255), rgb(255, 0, 0), rgb(0, 0, 255), rgb(0, 0, 0)];
    let (by, bh) = (hi * 2 / 3, hi / 8);
    let bw = (wi - 2 * hi / 10) / bars.len() as i32;
    let x0 = (wi - bw * bars.len() as i32) / 2;
    for (k, &col) in bars.iter().enumerate() {
        c.fill_rect(x0 + k as i32 * bw, by, bw, bh, col);
    }
    for k in 0..wi - 2 * x0 {
        let g = (k * 255 / (wi - 2 * x0).max(1)) as u8;
        c.fill_rect(x0 + k, by + bh + 8, 1, bh / 3, rgb(g, g, g));
    }
    c
}
