//! Theos: the entry point. Limine starts `kmain`, which sets up memory,
//! interrupts, the screens and every driver (graphics, USB, disks, sound), reads the settings,
//! lights a second monitor if there is one, and then runs the desktop's main loop: sleep until
//! an interrupt, handle input, let the apps and drivers do their work, and put what changed on
//! the screens. See README.md in this folder for a map of the source.

#![no_std]
#![no_main]
#![cfg_attr(target_arch = "x86_64", feature(abi_x86_interrupt))]

extern crate alloc;

#[macro_use]
mod serial; // must come first so kprintln! is visible to later modules
mod appabi;
mod apps;
mod backup;
mod bootscreen;
mod g3d;
mod math;
// Experiments and the Guide run as the tools program (apps/tools builds these same files);
// the kernel keeps only the screensavers, the Guide's targets and icon, and the self-test.
#[allow(dead_code)]
mod sim;
#[allow(dead_code)]
mod lab;
// The Clock, Calendar, Notes and Contacts run separately (apps/tools builds these files);
// the desktop keeps reading their files with them (alarms, reminders, birthdays, search).
#[allow(dead_code)]
mod calendar;
#[allow(dead_code)]
mod clock;
mod edid;
mod places;
mod holidays;
#[allow(dead_code)]
mod contacts;
#[allow(dead_code)]
mod notes;
#[allow(dead_code)]
mod textarea;
mod crash;
mod cursor;
mod ahci;
mod aml;
mod battery;
// Deep sleep, interrupts and timers, the processor and its other cores, and mapping device
// registers differ between PCs (x86-64) and 64-bit ARM computers (the Raspberry Pi): each
// has its own version of these modules, with the same functions.
#[cfg(target_arch = "x86_64")]
mod hibernate;
#[cfg(target_arch = "x86_64")]
mod sleep;
#[cfg(target_arch = "aarch64")]
#[path = "arch/aarch64/sleep.rs"]
mod sleep;
mod port;
#[cfg(target_arch = "x86_64")]
mod mmio;
#[cfg(target_arch = "aarch64")]
#[path = "arch/aarch64/mmio.rs"]
mod mmio;
#[cfg(target_arch = "aarch64")]
#[path = "arch/aarch64/ramfb.rs"]
mod ramfb;
mod firmware;
mod intel;
mod intelgt;
mod intelrender;
mod cpuspeed;
mod intelvd;
mod bt;
mod bta2dp;
mod sbc;
mod btfw;
mod btle;
mod i2c;
mod i2chid;
mod backlight;
mod laptop;
mod lan;
mod net;
mod e1000;
mod rtl8169;
mod iwl;
mod wifi;
mod desktop;
mod disk;
mod raid;
mod recover;
mod drivecheck;
mod display;
mod family;
// Shared with the document apps (apps/docs builds these files too), so parts are theirs alone.
#[allow(dead_code)]
mod doc;
mod diskmgr;
mod docapps;
#[allow(dead_code)]
mod docshell;
// The photo editor's steps, shared with Photos (apps/media) and printing.
#[allow(dead_code)]
mod edit;
// Photo retouching, shared with Photos (apps/media).
#[allow(dead_code)]
mod retouch;
mod soundfx;
mod tlsf;
mod graphicstest;
mod ehci;
mod files;
mod font;
mod frame;
mod media;
mod fs;
mod gfx;
mod guard;
mod gpu;
mod hda;
mod hc;
mod hid;
mod ohci;
mod uhci;
mod icons;
mod ide;
mod import;
// Picture formats, shared with the separate apps (the library builds these files too).
#[allow(dead_code)]
mod image;
#[allow(dead_code)]
mod imgfmt;
mod install;
#[cfg(target_arch = "x86_64")]
mod interrupts;
#[cfg(target_arch = "aarch64")]
#[path = "arch/aarch64/interrupts.rs"]
mod interrupts;
mod keymaps;
mod keys;
mod library;
mod memory;
// The media files' helpers, shared with the media apps (apps/media builds this file too).
#[allow(dead_code)]
mod movie;
mod msc;
#[cfg(target_arch = "x86_64")]
mod cpu;
#[cfg(target_arch = "aarch64")]
#[path = "arch/aarch64/cpu.rs"]
mod cpu;
mod hwmon;
mod nvme;
mod nvidia;
mod pci;
mod vmd;
#[allow(dead_code)]
mod pdf;
mod raster;
mod phone;
mod photos;
mod power;
mod print;
mod printers;
mod people;
mod printlang;
mod ps2;
mod osk;
mod touch;
mod sdhci;
mod pstouch;
mod rtc;
mod screen;
mod scrollbar;
mod settings;
mod settingsui;
mod clicks;
mod speak;
#[allow(dead_code)]
mod guide;
mod speech;
mod smbios;
mod smp;
#[allow(dead_code)]
mod spell;
mod scan;
#[allow(dead_code)]
mod textfield;
mod usb;
mod user;
mod optical;
mod search;
mod stamp;
mod xz;
mod update;
// Kernel signatures (Secure Boot): the boot loader's own code (loader/, MIT), shared.
#[path = "../loader/src/ed25519.rs"]
mod ed25519;
#[path = "../loader/src/sha512.rs"]
mod sha512;
#[path = "../loader/src/signed.rs"]
mod signed;
mod usbaudio;
mod usbprint;
mod uvc;
mod videoplane;
mod wallpaper;
mod video;
mod xhci;

use core::panic::PanicInfo;
use core::sync::atomic::Ordering::Relaxed;

use alloc::string::String;
use limine::request::{
    ExecutableCmdlineRequest, ExecutableFileRequest, FramebufferRequest, HhdmRequest, MemoryMapRequest, ModuleRequest, MpRequest, RequestsEndMarker, RequestsStartMarker,
    RsdpRequest, SmbiosRequest, StackSizeRequest,
};
#[cfg(target_arch = "aarch64")]
use limine::request::DateAtBootRequest;
use limine::BaseRevision;
use interrupts::{cpu_irq, hlt};

use cursor::Cursor;
use desktop::{Desktop, PowerRequest};
use settings::Settings;
use gfx::Canvas;
use interrupts::{HZ, TICKS};
use library::Storage;
use usb::Usb;
use ps2::Event;
use screen::Screen;

// ---- Limine boot protocol requests ---------------------------------------

#[used]
#[link_section = ".requests"]
static BASE_REVISION: BaseRevision = BaseRevision::new();

#[used]
#[link_section = ".requests"]
static FRAMEBUFFER_REQUEST: FramebufferRequest = FramebufferRequest::new();

#[used]
#[link_section = ".requests"]
static MEMORY_MAP_REQUEST: MemoryMapRequest = MemoryMapRequest::new();

#[used]
#[link_section = ".requests"]
static HHDM_REQUEST: HhdmRequest = HhdmRequest::new();

/// Image decoders use a fair amount of stack; Limine's default is only 64 KiB.
#[used]
#[link_section = ".requests"]
static STACK_SIZE_REQUEST: StackSizeRequest = StackSizeRequest::new().with_size(1024 * 1024);

/// Boot command line (from limine.conf "cmdline:"), e.g. "crashtest".
#[used]
#[link_section = ".requests"]
static EXECUTABLE_CMDLINE_REQUEST: ExecutableCmdlineRequest = ExecutableCmdlineRequest::new();

/// ACPI tables (for shutting down and restarting).
#[used]
#[link_section = ".requests"]
static RSDP_REQUEST: RsdpRequest = RsdpRequest::new();

/// The date and time at start-up, from the firmware (64-bit ARM computers have no CMOS clock).
#[cfg(target_arch = "aarch64")]
#[used]
#[link_section = ".requests"]
static DATE_AT_BOOT_REQUEST: DateAtBootRequest = DateAtBootRequest::new();

/// The other processor cores: Limine starts them and parks them for Theos to take over.
#[used]
#[link_section = ".requests"]
static MP_REQUEST: MpRequest = MpRequest::new();

/// The SMBIOS tables (what the motherboard, BIOS and memory are).
#[used]
#[link_section = ".requests"]
static SMBIOS_REQUEST: SmbiosRequest = SmbiosRequest::new();

/// The kernel file itself, which tells us which disk we booted from.
#[used]
#[link_section = ".requests"]
static EXECUTABLE_FILE_REQUEST: ExecutableFileRequest = ExecutableFileRequest::new();

/// Files the bootloader loaded for us (the photos on the boot drive, for now).
#[used]
#[link_section = ".requests"]
static MODULE_REQUEST: ModuleRequest = ModuleRequest::new();

#[used]
#[link_section = ".requests_start_marker"]
static _REQUESTS_START: RequestsStartMarker = RequestsStartMarker::new();

#[used]
#[link_section = ".requests_end_marker"]
static _REQUESTS_END: RequestsEndMarker = RequestsEndMarker::new();

// ---- Kernel entry ---------------------------------------------------------

/// Where Limine starts the kernel: switch on the floating-point and vector unit (SSE) before
/// any compiled code can use it, line the stack up the way compiled code expects, then go on
/// in `kernel_main`. (AVX is switched on later, by `cpu::enable_simd`.)
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
#[no_mangle]
extern "C" fn kmain() -> ! {
    core::arch::naked_asm!(
        "mov rax, cr0",
        "and rax, -13", // EM and TS off
        "or rax, 2",    // MP on
        "mov cr0, rax",
        "mov rax, cr4",
        "or rax, 0x600", // OSFXSR, OSXMMEXCPT
        "mov cr4, rax",
        "and rsp, -16",
        "call {main}",
        "ud2",
        main = sym kernel_main,
    )
}

/// The same on 64-bit ARM: the floating-point and vector unit on (CPACR_EL1.FPEN), the
/// stack lined up, then `kernel_main`.
#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
#[no_mangle]
extern "C" fn kmain() -> ! {
    core::arch::naked_asm!(
        "mrs x9, cpacr_el1",
        "orr x9, x9, #(3 << 20)",
        "msr cpacr_el1, x9",
        "isb",
        // Limine starts us on SP_EL0; interrupts use SP_EL1, so carry on with that.
        "mov x9, sp",
        "and x9, x9, #-16",
        "msr spsel, #1",
        "mov sp, x9",
        "bl {main}",
        "brk #1",
        main = sym kernel_main,
    )
}

/// The processor's count when Theos was entered, to tell how long starting took.
static ENTERED: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

extern "C" fn kernel_main() -> ! {
    ENTERED.store(cpu::raw_clock(), Relaxed);
    cpu::enable_simd();
    #[cfg(target_arch = "aarch64")]
    mmio::setup_core();
    serial::init();
    kprintln!("theos: kernel entered (build {}, {})", crate::stamp::build(), if cfg!(target_arch = "aarch64") { "64-bit ARM" } else { "64-bit PC" });

    assert!(BASE_REVISION.is_supported(), "bootloader does not support our protocol revision");

    let mmap = MEMORY_MAP_REQUEST.get_response().expect("no memory map");
    let hhdm = HHDM_REQUEST.get_response().expect("no HHDM").offset();
    let (heap, total) = memory::init(mmap.entries(), hhdm);
    kprintln!("theos: heap {} MiB (of {} MiB usable RAM)", heap >> 20, total >> 20);
    // The firmware's ACPI tables: on PCs they say where the interrupt controllers and the
    // reference clocks are; on ARM also the serial port, whose log's start (so far only in
    // memory) goes out once it's found.
    if let Some(r) = RSDP_REQUEST.get_response() {
        let a = r.address() as u64;
        firmware::init(if a >= hhdm { a - hhdm } else { a });
    }
    // Boot option "testvmd": QEMU's NVMe drives as if behind an Intel VMD controller.
    if boot_option("testvmd") {
        vmd::set_test();
    }
    #[cfg(target_arch = "aarch64")]
    {
        serial::find_uart();
        if let Some(r) = DATE_AT_BOOT_REQUEST.get_response() {
            rtc::start(r.timestamp().as_secs());
        }
        // The Raspberry Pi 4: its USB controller and screen don't see the processor's caches
        // (boot option "uncacheddma" tries that way in a virtual machine), and its PCI Express
        // is its own kind (its registers at 0xFD500000; the memory window, where the USB
        // controller's registers are, at 0x6_0000_0000 for the processor, 0xF8000000 for PCI).
        let pi4 = firmware::raspberry_pi4();
        if pi4 || boot_option("uncacheddma") {
            memory::set_dma_uncached();
            kprintln!("theos: {}devices don't see the processor's caches: DMA buffers are used uncached", if pi4 { "Raspberry Pi 4: " } else { "" });
        }
        if pi4 {
            pci::set_brcm(0xFD50_0000, 0x6_0000_0000, 0xF800_0000);
        } else if let Some(&(phys, _, first, last)) = firmware::ecam().first() {
            // PCI configuration space, mapped into memory (the first segment).
            pci::set_ecam(phys, first, last);
        }
    }
    // Free memory below 1 MB, for the code that wakes the computer from deep sleep.
    let low: alloc::vec::Vec<(u64, u64)> = mmap.entries().iter().filter(|e| e.entry_type == limine::memory_map::EntryType::USABLE && e.base < 0x10_0000).map(|e| (e.base, e.length)).collect();
    sleep::init(&low);
    #[cfg(target_arch = "x86_64")]
    hibernate::init(mmap.entries());
    kprintln!("cpu: floating-point and vector unit {}", cpu::simd_text());
    // AES by the processor's own instructions where it has them (checked first).
    let aes_hw = math::aes::set_hardware(cpu::aes());
    kprintln!(
        "cpu: AES {}",
        match (cpu::aes(), aes_hw) {
            (_, true) => "by the processor's own instructions (they gave FIPS-197's answers)",
            (true, false) => "with tables: the processor's instructions didn't give FIPS-197's answers",
            _ => "with tables (no AES instructions on this processor)",
        }
    );

    let screen = FRAMEBUFFER_REQUEST
        .get_response()
        .and_then(|resp| resp.framebuffers().next())
        .and_then(|fb| Screen::new(&fb));
    let Some(mut screen) = screen else {
        kprintln!("theos: no usable 32-bpp framebuffer");
        halt();
    };
    // Boot option "secondtest" (QEMU has no second monitor): the right part of the screen plays
    // one, which "lights" 3 seconds after start; the PC's screen is the rest.
    let second_test = boot_option("secondtest").then(|| {
        let (fw, fh, base, pitch) = (screen.width, screen.height, screen.base_addr(), screen.pitch());
        let w1 = fw * 5 / 8;
        screen.set_mode(base as *mut u8, w1, fh, pitch);
        let right = base + w1 as u64 * 4;
        Screen::raw(right as *mut u8, fw - w1, fh, pitch, (16, 8, 0)).clear();
        (right, (fw - w1) as u32, (fh * 2 / 3) as u32, pitch as u32)
    });
    // Where devices don't see the caches, neither does the display controller: draw on the
    // screen through an uncached view of it.
    #[cfg(target_arch = "aarch64")]
    if memory::dma_uncached() && screen.base_addr() >= hhdm {
        let (fw, fh, pitch) = (screen.width, screen.height, screen.pitch());
        let v = memory::map_wc(screen.base_addr() - hhdm, (pitch * fh) as u64);
        screen.set_mode(v as *mut u8, fw, fh, pitch);
    }
    let (w, h) = (screen.width, screen.height);
    screen.register_for_crashes();
    kprintln!("theos: framebuffer {}x{}", w, h);
    // The boot screen, until the desktop is ready.
    bootscreen::show(&screen);
    bootscreen::step(&screen, 3, 18, "Getting the screens ready...");
    #[cfg(target_arch = "x86_64")]
    kprintln!("display: framebuffer memory is cached {:?}, PAT {:#018x}", memory::caching_of(screen.base_addr()), unsafe { x86_64::registers::model_specific::Msr::new(0x277).read() });
    #[cfg(not(target_arch = "x86_64"))]
    kprintln!("display: framebuffer memory is mapped {:?}", memory::caching_of(screen.base_addr()));
    // The screen modes the firmware offers, and what the monitor says about itself.
    if let Some(fb) = FRAMEBUFFER_REQUEST.get_response().and_then(|resp| resp.framebuffers().next()) {
        let modes: alloc::vec::Vec<(u32, u32, u16)> = fb.modes().unwrap_or(&[]).iter().map(|m| (m.width as u32, m.height as u32, m.bpp)).collect();
        display::init(&modes, (w as u32, h as u32), fb.edid());
    }
    gpu::init(screen.base_addr().wrapping_sub(hhdm));
    // Boot option "testoptimus": ask the firmware for a second graphics chip's VBIOS (`_ROM`)
    // even with no such chip there (QEMU, with a table that has one).
    if boot_option("testoptimus") {
        nvidia::optimus::set_test();
    }
    // NVIDIA driver, stage 1 (only reads). Boot option "nonvidia" skips it.
    if !EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).is_some_and(|c| c.split_whitespace().any(|w| w == "nonvidia")) {
        let nv = gpu::GPUS.lock().iter().find(|g| g.vendor == gpu::Vendor::Nvidia).map(|g| (g.bars.first().copied(), g.bars.get(1).copied(), g.at));
        if let Some((Some(bar0), bar1, at)) = nv {
            nvidia::probe(bar0, bar1, screen.base_addr().wrapping_sub(hhdm), at, screen.base_addr(), screen.pitch());
        }
    }
    // Monitors the firmware switched on: each gets its own picture. (With one, a second
    // monitor needs a native driver for the card; see docs/graphics.md.)
    if let Some(resp) = FRAMEBUFFER_REQUEST.get_response() {
        let fbs: alloc::vec::Vec<_> = resp.framebuffers().collect();
        kprintln!("display: the firmware set up {} screen(s)", fbs.len());
        for (i, fb) in fbs.iter().enumerate() {
            kprintln!("display:   screen {}: {}x{}, {} bpp, monitor info {}", i + 1, fb.width(), fb.height(), fb.bpp(), if fb.edid().is_some() { "yes" } else { "no" });
        }
        display::set_screens(fbs.len());
    }
    // Boot option "novbe": leave QEMU's graphics alone, as on a real PC (for testing scaling).
    if !EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).is_some_and(|c| c.split_whitespace().any(|w| w == "novbe")) {
        display::init_driver();
    }

    // Which disk did we boot from? (Its GPT disk ID; lets Theos keep its library on its own stick.)
    let boot_disk: Option<[u8; 16]> = EXECUTABLE_FILE_REQUEST.get_response().and_then(|r| r.file().gpt_disk_id()).map(|u| {
        let mut g = [0u8; 16];
        g[0..4].copy_from_slice(&u.a.to_le_bytes());
        g[4..6].copy_from_slice(&u.b.to_le_bytes());
        g[6..8].copy_from_slice(&u.c.to_le_bytes());
        g[8..16].copy_from_slice(&u.d);
        g
    });
    match boot_disk {
        Some(g) => kprintln!("theos: booted from GPT disk {:02x}{:02x}{:02x}{:02x}-...", g[3], g[2], g[1], g[0]),
        None => kprintln!("theos: boot disk has no GPT id"),
    }

    bootscreen::step(&screen, 18, 26, "Getting the keyboard and mouse ready...");
    interrupts::init(!boot_option("legacytimer"));
    // The application layer: apps that run as programs of their own.
    user::init();
    ps2::set_bounds(w, h);
    // PS/2 keyboards and mice are a PC thing (ARM computers have USB ones only).
    #[cfg(target_arch = "x86_64")]
    {
        let mouse_ok = ps2::init();
        kprintln!(
            "theos: ps2 mouse init {}{}",
            if mouse_ok { "ok" } else { "FAILED" },
            match ps2::touchpad() {
                Some(_) => " (touchpad in its own mode)",
                None if ps2::has_wheel() => " (scroll wheel)",
                None => "",
            }
        );
    }
    // Boot option "floodtest": the same line 500 times; the log keeps the first 40 and every
    // 100th after (a device failing over and over can't push everything else out).
    if boot_option("floodtest") {
        for _ in 0..500 {
            kprintln!("floodtest: the same line again");
        }
    }
    kprintln!("theos: stack {}", if STACK_SIZE_REQUEST.get_response().is_some() { "1 MiB" } else { "default (64 KiB)" });
    cpu_irq::enable(); // the timer drives timeouts from here on
    // Boot option "straytest": fire the interrupts real PCs send unasked (spurious IRQ 7/15,
    // a stray APIC vector, the APIC spurious vector, an NMI); Theos must carry on.
    #[cfg(target_arch = "x86_64")]
    if EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).is_some_and(|c| c.split_whitespace().any(|w| w == "straytest")) {
        unsafe {
            x86_64::instructions::interrupts::software_interrupt::<39>();
            x86_64::instructions::interrupts::software_interrupt::<47>();
            x86_64::instructions::interrupts::software_interrupt::<0x50>();
            x86_64::instructions::interrupts::software_interrupt::<0xFF>();
            x86_64::instructions::interrupts::software_interrupt::<2>();
        }
        kprintln!("theos: stray interrupt test survived ({} ignored)", interrupts::STRAY.load(Relaxed));
    }

    // Everything (timeouts, double-clicks, the clock) depends on the timer: make sure it ticks.
    // (A local APIC timer that doesn't tick within about half a second: the old PIT instead.)
    #[allow(unused_mut)]
    let mut start = TICKS.load(Relaxed);
    let mut spins: u64 = 0;
    #[cfg(target_arch = "x86_64")]
    let (t0, half_second) = (cpu::timestamp(), cpu::tsc_per_us() * 500_000);
    while TICKS.load(Relaxed) < start + 2 {
        spins += 1;
        #[cfg(target_arch = "x86_64")]
        if interrupts::apic_timer() && cpu::timestamp().wrapping_sub(t0) > half_second {
            interrupts::fall_back_to_pit();
            start = TICKS.load(Relaxed);
            spins = 0;
        }
        if spins > 2_000_000_000 {
            panic!("The system timer isn't sending interrupts on this computer, so Theos can't run yet.");
        }
        core::hint::spin_loop();
    }
    // From here the timer needn't tick steadily (boot option "notickless": it does).
    interrupts::tickless_start(!boot_option("notickless"));

    // The processor, the motherboard and its sensors (Settings, This PC, and the log).
    bootscreen::step(&screen, 26, 32, "Waking up the processor's cores...");
    // The cores' APIC IDs, for counting cores and threads (hybrid processors too).
    // (Without the boot loader's list, from the ACPI tables: Theos's own loader leaves the
    // other cores to Theos.)
    #[cfg(target_arch = "x86_64")]
    let core_ids: alloc::vec::Vec<u32> = match MP_REQUEST.get_response() {
        Some(mp) => mp.cpus().iter().map(|c| c.lapic_id).collect(),
        None => firmware::local_apics(),
    };
    #[cfg(target_arch = "x86_64")]
    cpu::set_apic_ids(core_ids.clone());
    kprintln!("cpu: {}", cpu::describe());
    // Boot option "msrtest": a register no processor has must read as "not there", not crash.
    #[cfg(target_arch = "x86_64")]
    if EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).is_some_and(|c| c.split_whitespace().any(|w| w == "msrtest")) {
        let apic = unsafe { x86_64::registers::model_specific::Msr::new(0x1b).read() };
        kprintln!(
            "cpu: probes: missing {:?}, APIC base {:x?} (direct {:#x}), x2APIC ID {:x?}, MPERF {:x?}, P-state 0 {:x?}",
            interrupts::rdmsr_safe(0x0bad_c0de), interrupts::rdmsr_safe(0x1b), apic, interrupts::rdmsr_safe(0x802), interrupts::rdmsr_safe(0xe7), interrupts::rdmsr_safe(0xc001_0064)
        );
    }
    if let Some(e) = SMBIOS_REQUEST.get_response().and_then(|r| r.entry_64().or(r.entry_32())) {
        let a = e.get() as u64;
        smbios::init(if a >= hhdm { a - hhdm } else { a });
    }
    // Boot option "testsensors=nuvoton|ite|fintek|msi|nct6775|nct6776|winbond|w83667": a pretend sensor chip.
    #[cfg(target_arch = "x86_64")]
    if let Some(kind) = EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).and_then(|c| c.split_whitespace().find_map(|w| w.strip_prefix("testsensors="))) {
        hwmon::set_test(kind);
    }
    #[cfg(target_arch = "x86_64")]
    kprintln!("hwmon: {}", hwmon::init());
    // Boot option "onecore": leave the other cores alone (started by the boot loader, they sleep).
    let one_core = EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).is_some_and(|c| c.split_whitespace().any(|w| w == "onecore"));
    if let Some(mp) = MP_REQUEST.get_response() {
        if one_core {
            smp::park(mp);
        } else {
            smp::init(mp);
        }
    } else {
        #[cfg(target_arch = "x86_64")]
        if one_core {
            kprintln!("smp: {} more cores left asleep (boot option onecore)", core_ids.len().saturating_sub(1));
        } else {
            smp::start_others(&core_ids);
        }
    }
    smp::bench();
    // 3D drawing and the natural voice are spread over the same cores.
    g3d::set_runner(smp::run, smp::threads());
    g3d::stage::set_clock(cpu::now_us);
    speech::vits::set_runner(smp::run);
    // From here another core keeps the boot screen's bar moving.
    bootscreen::animate();
    cpu::sample(); // starts the clock and power counters
    if let Some(r) = hwmon::read() {
        kprintln!("hwmon: {}", hwmon::describe(&r));
    }

    // USB: controllers, keyboards/mice, and drives already plugged in.
    bootscreen::step(&screen, 32, 72, "Looking for disks, USB drives and the keyboard and mouse...");
    let t0 = TICKS.load(Relaxed);
    // Internal disks first: if Theos started from one, it isn't waiting for a USB stick.
    let mut disks = disk::scan();
    let boot_internal = boot_disk.is_some_and(|id| {
        disks.iter_mut().any(|d| {
            let total = d.blocks;
            fs::part::disk_guid(d, total) == Some(id)
        })
    });
    // Boot option "testcd": a pretend CD drive with an audio CD in it (QEMU can't emulate one).
    if EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).is_some_and(|c| c.split_whitespace().any(|w| w == "testcd")) {
        optical::found(optical::Link::Test);
    }
    let mut usb = Usb::init(boot_disk, boot_disk.is_some() && !boot_internal);
    // Boot option "testphone": a pretend phone (QEMU can't emulate one here).
    if EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).is_some_and(|c| c.split_whitespace().any(|w| w == "testphone")) {
        usb.add_test_phone();
    }
    // Boot option "testhealth": the internal disks say they are failing (to see the warning).
    if boot_option("testhealth") {
        disk::TEST_FAILING.store(true, Relaxed);
    }
    let mut storage = Storage::init(&mut usb, disks);
    kprintln!("theos: usb ready in {} ms, {} drive(s)", (TICKS.load(Relaxed) - t0) * 1000 / HZ, usb.drives.len());
    // Installs from before the boot screen: the boot loader stays quiet from the next start.
    display::ensure_quiet_boot(&mut storage, &mut usb);

    // Sound card (Intel HD Audio).
    bootscreen::step(&screen, 72, 80, "Getting the sound ready...");
    hda::init(&pci::scan());
    backlight::init(&pci::scan());
    intel::init(&pci::scan());
    if EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).is_some_and(|c| c.split_whitespace().any(|w| w == "soundtest")) {
        hda::self_test(&mut || {
            usb.poll();
        });
    }

    // Power off / restart need the ACPI tables.
    let rsdp_phys = RSDP_REQUEST.get_response().map(|r| {
        let a = r.address() as u64;
        if a >= hhdm { a - hhdm } else { a }
    });
    let acpi = rsdp_phys.and_then(power::init);
    // A laptop's batteries: the firmware's own code reads them, on another core.
    if let Some(rsdp) = rsdp_phys {
        let cmdline = EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).unwrap_or("");
        aml::start(rsdp, cmdline);
    }

    // A memory put aside by Hibernate: carried on from, instead of starting afresh (this
    // doesn't come back if it works).
    #[cfg(target_arch = "x86_64")]
    let hibernate_note = if boot_option("nohibernate") { None } else { come_back(&mut storage, &mut usb, &screen) };
    #[cfg(not(target_arch = "x86_64"))]
    let hibernate_note: Option<&'static str> = None;

    // Settings (saved in the library), then the display scale they ask for.
    bootscreen::step(&screen, 80, 86, "Opening your settings...");
    let mut settings = match storage.read_root_file(&mut usb, "Settings.txt") {
        Some(t) => Settings::from_text(core::str::from_utf8(&t).unwrap_or(""), w, h),
        None => Settings::defaults(w, h),
    };
    kprintln!("settings: {:?}", settings);
    // The system's random numbers (games, shuffles, RAND): seeded from the processor's cycle
    // counter, the clock and when the computer started.
    math::rand::seed(cpu::timestamp() ^ (rtc::fat_timestamp() as u64) << 20 ^ cpu::now_us().rotate_left(40));
    // Boot options "keyboard=<layout>" and "keyboard2=<layout>" (underscores for spaces, as
    // "keyboard=German" or "keyboard2=Russian"): those layouts, as if chosen in Settings.
    {
        let words = EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).unwrap_or("");
        let named = |key: &str| words.split_whitespace().find_map(|w| w.strip_prefix(key)).map(|n| n.replace('_', " ")).and_then(|n| keys::layout_names().position(|l| l.eq_ignore_ascii_case(&n)));
        if let Some(i) = named("keyboard=") {
            settings.keyboard = i as u8;
        }
        if let Some(i) = named("keyboard2=") {
            settings.keyboard2 = i as u8 + 1;
        }
    }
    keys::set_layouts(settings.keyboard as usize, settings.keyboard2.checked_sub(1).map(usize::from));
    ps2::set_pointer(settings::pointer_percent(settings.pointer_speed), settings::pointer_percent(settings.pad_speed), settings.pointer_accel, settings::SCROLL_SPEEDS[settings.scroll.min(settings::SCROLL_SPEEDS.len() - 1)].1);
    display::REFRESH.store(settings.refresh, core::sync::atomic::Ordering::Relaxed);
    nvidia::evo::REFRESH.store(settings.refresh, core::sync::atomic::Ordering::Relaxed);
    clicks::set(settings::DOUBLE_CLICK[settings.dbl_speed].1, settings.one_click, settings.steady);
    gfx::set_bold_all(settings.bold_text);
    speak::set_voice(settings.speech_voice());
    speak::set_natural(settings.natural_voice);
    if boot_option("saytest") {
        speak::SAY_TEST.store(true, Relaxed);
    }
    spell::set_mode(settings.spelling);
    hda::set_volume(settings.volume);
    soundfx::set(settings.tone());
    hda::choose(settings.sound_out);
    if let Some(t) = storage.read_root_file(&mut usb, "Dictionary.txt") {
        spell::load_user(core::str::from_utf8(&t).unwrap_or(""));
    }
    // The resolution to show the desktop at (switching the card, or scaled up). The boot
    // screen is drawn again if the picture changed size.
    let before = (screen.width, screen.height, screen.base_addr());
    bootscreen::pause();
    let mut view = apply_view(&mut screen, (w, h), boot_resolution().unwrap_or(settings.resolution));
    if (screen.width, screen.height, screen.base_addr()) != before {
        bootscreen::show(&screen);
        bootscreen::step(&screen, 86, 90, "Opening your settings...");
    }
    bootscreen::animate();
    if !settings.size_fits(settings.size, view.res.0, view.res.1) {
        settings.size = 0;
    }
    // Boot option "oldscale": the larger text sizes drawn small and enlarged, as before.
    {
        let cmdline = EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).unwrap_or("");
        NATIVE.store(!cmdline.split_whitespace().any(|w| w == "oldscale"), Relaxed);
    }
    let mut scale = settings.scale();
    let (mut lw, mut lh) = view.logical(scale);
    ps2::set_bounds(lw, lh);

    // Files on the boot drive (loaded into memory by the bootloader): for the media apps
    // (the Video Editor's clips, Photos' pictures when there's no Theos storage).
    let files = MODULE_REQUEST.get_response().map(|r| r.modules()).unwrap_or(&[]);
    for f in files.iter() {
        let path = f.path().to_str().unwrap_or("?");
        let name = String::from(path.rsplit('/').next().unwrap_or(path));
        let bytes: &'static [u8] = unsafe { core::slice::from_raw_parts(f.addr(), f.size() as usize) };
        movie::BOOT_FILES.lock().push((name, bytes));
    }

    // A second monitor: lit by Theos's NVIDIA driver now (unless Settings say to use the main
    // screen only, or boot option "nolight"), when Settings ask for it later, or from the
    // diagnostics (F12, then L: its test picture shows for 3 seconds before the desktop).
    let no_light = boot_option("nolight");
    let mut second: Option<Screen> = None;
    let mut second_lit_at: Option<u64> = None;
    // Tries so far (a monitor that doesn't answer gets one more, when Settings change).
    let mut light_tries = 0;
    if !no_light && settings.screens != 2 && display::waiting_monitor().is_some() {
        bootscreen::step(&screen, 88, 96, "Switching on the second monitor...");
        light_tries += 1;
        kprintln!("theos: {}", display::light_waiting());
        second = display::lit_monitor().map(|found| use_second(found, false));
        // Its sound may be the one chosen.
        hda::choose(settings.sound_out);
    }

    bootscreen::step(&screen, 96, 100, "Almost ready...");
    let mut canvas = Canvas::new(lw, lh);
    // What changed on the desktop this turn (tiles of 16 by 16), as the screens found it
    // while sending only that: the second monitor and the Recording Studio use it too.
    let mut changes = math::diff::TileMap::new(lw, lh);
    let mut desktop = Desktop::new(lw, lh, usb, storage, settings, view.res);
    desktop.main_fb_phys = memory::phys_of(screen.base_addr() as *const u8);
    // The pointer by the graphics chip's own pointer plane where it has one Theos can use
    // (boot option "cursor=software": always drawn in the picture).
    intel::set_main_fb(desktop.main_fb_phys);
    let boot_words = EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).unwrap_or("");
    if boot_words.split_whitespace().any(|w| w == "cursor=software") {
        intel::cursor_software_only();
    }
    // Boot option "testflip": two frames shown in turn, tried on the first screen.
    if boot_words.split_whitespace().any(|w| w == "testflip") {
        screen.test_flip();
    }
    // Deep sleep: the firmware must be able to, and Theos must be able to light the screen
    // again afterwards (its own driver for QEMU's graphics, or for Intel's).
    let screen_back = display::vbe_present() || intel::can_restore();
    let deep = power::s3_possible(acpi.as_ref()) && sleep::low_page().is_some() && screen_back && !boot_option("nodeepsleep");
    sleep::AVAILABLE.store(deep, Relaxed);
    desktop.set_deep_sleep(deep, !display::vbe_present());
    desktop.set_hibernate(cfg!(target_arch = "x86_64") && acpi.is_some() && !boot_option("nohibernate"));
    // Boot option "failtest=<how>:<app>" (how: panic, fault or hang, and for an app that runs
    // separately also kernel, greedy, forbidden, stack, nonsense; several with commas between;
    // the app's name with underscores for spaces): that app fails that way when it next
    // draws itself.
    if let Some((how, name)) = boot_words.split_whitespace().find_map(|w| w.strip_prefix("failtest=")).and_then(|t| t.split_once(':')) {
        if let Some(app) = desktop::app_named(&name.replace('_', " ")) {
            desktop.set_fail_test(how, app);
        }
    }
    if let Some(why) = hibernate_note {
        desktop.say(&alloc::format!("Theos started afresh: {}. What was open when it hibernated wasn't brought back.", why));
    }
    desktop.check_deep_sleep();
    // Deep idle states for the cores (see cpu.rs), tried carefully: marked in the settings
    // as "being tried" before they're switched on, and as working a minute later. A start
    // that finds the mark still there knows the last one hung or was switched off within
    // that minute, and leaves them off.
    let deep_idle = cpu::deep_idle_hint().filter(|_| !boot_option("nodeepidle"));
    let mut idle_confirm_at = None;
    match (deep_idle, desktop.settings().deep_idle) {
        (None, _) => kprintln!("cpu: idle cores halt (no deeper idle states Theos uses on this processor)"),
        (Some(_), 1) => {
            kprintln!("cpu: deep idle was being tried when Theos last stopped; left off from now on");
            desktop.set_deep_idle_mark(3);
        }
        (Some(_), 3) => kprintln!("cpu: deep idle is off (it didn't work here before)"),
        (Some((hint, states)), was) => {
            // Only once the mark is safely saved (so not without Theos storage).
            if was == 2 || desktop.set_deep_idle_mark(1) {
                cpu::set_deep_idle(Some(hint));
                kprintln!("cpu: idle cores sleep deeply (MWAIT hint {:#x} of states {:#x}{})", hint, states, if was == 2 { "" } else { "; on trial for a minute" });
                if was != 2 {
                    idle_confirm_at = Some(TICKS.load(Relaxed) + 60 * HZ);
                }
            } else {
                kprintln!("cpu: deep idle not tried (nowhere to note the trial)");
            }
        }
    }
    // The processor's speed, chosen by Theos from here on where it knows how (`cpuspeed`;
    // boot option "nospeedcontrol": left where the firmware set it).
    cpuspeed::init(boot_words);
    // The graphics chip's own engines (Intel Sandy and Ivy Bridge: `intelgt`): the blitter puts
    // the desktop on the screen, the video engine decodes H.264, each only once it passed its
    // test. Tried as carefully as deep idle: marked "being tried" before they're started and
    // "working" 20 seconds after the desktop is up, so a start that hung, or one that was
    // switched off within those seconds (a screen that looked wrong), leaves them alone from
    // then on. Boot option "tryengines" tries again; "noengines" never does.
    let mut engines_confirm_at = None;
    if boot_option("fakeengines") {
        // (QEMU has no Intel graphics: the processor plays the blitter.)
        intelgt::init_fake();
    } else if intel::engine_chip().is_some() && !boot_option("noengines") {
        // (A mark about another revision of the engine code says nothing about this one.)
        let was = if boot_option("tryengines") { 0 } else { intelgt::marked(desktop.settings().engines) };
        match was {
            1 => {
                kprintln!("intelgt: the graphics chip's engines were being tried when Theos last stopped; left alone from now on (boot option tryengines tries again)");
                desktop.set_engines_mark(intelgt::mark(3));
            }
            3 => kprintln!("intelgt: the graphics chip's engines are left alone (they didn't work here before; boot option tryengines tries again)"),
            _ => {
                // Only once the mark is safely saved (so not without Theos storage).
                if was == 2 || desktop.set_engines_mark(intelgt::mark(1)) {
                    intelgt::init(boot_words);
                    if was != 2 {
                        engines_confirm_at = Some(TICKS.load(Relaxed) + 20 * HZ);
                        kprintln!("intelgt: on trial for 20 seconds");
                    }
                } else {
                    kprintln!("intelgt: the graphics chip's engines aren't tried (nowhere to note the trial: no Theos storage)");
                }
            }
        }
    }
    if let Some(t) = intelgt::screen_target(memory::phys_of(screen.base_addr() as *const u8), screen.base_addr(), screen.width, screen.height, screen.pitch()) {
        screen.set_engine(t);
    }
    kprintln!(
        "sleep: deep sleep {}",
        if deep { "available" } else if !power::s3_possible(acpi.as_ref()) { "not offered by the firmware" } else if !screen_back { "not used: Theos can't light this screen again afterwards yet" } else { "not available" }
    );
    let mut lay = spread(&mut desktop, &mut canvas, (lw, lh), second.as_ref(), scale);
    bootscreen::finish(&screen);
    blank_unused(&lay, &screen, view.dst, second.as_ref());
    let (cx, cy) = lay.main_centre();
    ps2::warp(cx, cy);
    desktop.show_library();
    let (hh, mm, _) = rtc::time();
    desktop.set_clock(hh, mm);
    desktop.draw(&mut canvas);
    canvas.filter(desktop.settings().filter(), None);
    present_all(&canvas, &lay, scale, &screen, view.dst, second.as_ref(), None, &mut changes);

    // The mouse moves in desktop (logical) pixels; each screen draws the pointer when it's on
    // that screen's part of the desktop.
    let mut cursor = Cursor::new();
    let mut cursor2 = Cursor::new();
    // Shaking the mouse makes the pointer big for a moment (to find it).
    let mut shake = cursor::Shake::new();
    // The magnifier's lens, where it was drawn: (screen, the canvas area it covers), and the
    // zoom it was drawn at.
    let mut lens: Option<(usize, (usize, usize, usize, usize))> = None;
    let mut lens_zoom = 1usize;
    cursor.set_zoom(lay.cursor_zoom(0, &screen, view.dst));
    cursor.use_hardware(&screen, 0);
    let (mut mx, mut my) = ps2::mouse_pos();
    place_pointer(&mut cursor, &screen, &lay, 0, mx, my, view.dst);
    if let Some(s2) = &second {
        cursor2.set_zoom(lay.cursor_zoom(1, s2, full_of(s2)));
        place_pointer(&mut cursor2, s2, &lay, 1, mx, my, full_of(s2));
    }
    kprintln!("theos: display {}x{}, desktop {}x{} (scale {}%)", view.res.0, view.res.1, lay.w, lay.h, scale * 50);
    kprintln!("theos: desktop ready");
    // How long that took: from Theos's first instruction, and from the power button (the
    // firmware's own start-up and the boot menu come before Theos).
    let (entered, now) = (ENTERED.load(Relaxed), cpu::raw_clock());
    let ms = |count: u64| count / cpu::tsc_per_us() / 1000;
    kprintln!("theos: started in {} ms ({} ms after the computer was switched on)", ms(now.saturating_sub(entered)), ms(now));
    kprintln!("cpu: {}", cpu::describe_sample(&cpu::sample()));
    let crash_test = EXECUTABLE_CMDLINE_REQUEST
        .get_response()
        .map(|r| r.cmdline().to_bytes().windows(9).any(|w| w == b"crashtest"))
        .unwrap_or(false);
    let crash_at = TICKS.load(Relaxed) + 2 * HZ;
    // Boot option "testprinter=ipp|pcl|pclmono": a printer whose jobs come out of COM2 (for testing).
    let cmdline = EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).unwrap_or("");
    if let Some(kind) = cmdline.split_whitespace().find_map(|w| w.strip_prefix("testprinter=")) {
        desktop.set_test_printer(print::test_printer(kind));
    }
    // Boot option "testscanner": a pretend scanner in Printers.
    if cmdline.split_whitespace().any(|w| w == "testscanner") {
        desktop.set_test_scanner();
    }
    // Boot option "selftest=card": write a file to the SD card in the slot and read it back.
    if cmdline.split_whitespace().any(|w| w == "selftest=card") {
        let r = desktop.usb_mut().self_test_card();
        kprintln!("selftest: card {}", if r.is_ok() { "PASSED" } else { "FAILED" });
        if let Err(e) = r {
            kprintln!("selftest: {}", e);
        }
    }
    // Boot option "selftest=copyto": files added to every USB drive Theos may write to (FAT,
    // exFAT, Linux, Mac), read back and compared ("selftest-delay=<seconds>": that long after
    // start, for cards put in later).
    if cmdline.split_whitespace().any(|w| w == "selftest=copyto") {
        match cmdline.split_whitespace().find_map(|w| w.strip_prefix("selftest-delay=")).and_then(|s| s.parse::<u64>().ok()) {
            Some(delay) => usb::COPY_TEST_AT.store(TICKS.load(Relaxed) + delay * HZ + 1, Relaxed),
            None => {
                desktop.usb_mut().self_test_copy_to();
            }
        }
    }
    // Boot option "network": the local network switched on (as "Find network printers" in
    // Printers does), for tests.
    if cmdline.split_whitespace().any(|w| w == "network") {
        desktop.set_network(true);
    }
    // Boot option "selftest=drivecheck": the real size of every USB drive and card checked,
    // as Disks' "Check real size" does (tools/fakedrive.py makes a fake one for QEMU).
    if cmdline.split_whitespace().any(|w| w == "selftest=drivecheck") {
        desktop.usb_mut().self_test_drive_check();
    }
    // Boot option "selftest=originals": check edited-photo originals survive rename/move/bin.
    if cmdline.split_whitespace().any(|w| w == "selftest=originals") {
        desktop.self_test_originals();
    }
    // Boot option "open=<app>": open that app straight away (tests, screenshots).
    for w in cmdline.split_whitespace() {
        if let Some(name) = w.strip_prefix("open=") {
            desktop.open_named(name);
        }
    }
    // Boot option "testwifi": the Printers app's Wi-Fi panel with made-up networks (an emulator
    // has no Wi-Fi chip to show it with).
    if cmdline.split_whitespace().any(|w| w == "testwifi") {
        desktop.pretend_wifi();
    }
    // Boot option "testmenu": open the Applications menu at startup (screenshots, layout checks).
    if cmdline.split_whitespace().any(|w| w == "testmenu") {
        desktop.show_apps_menu();
    }
    // Boot option "testtouch": pretend touches (tap, tap, swipe) on the desktop.
    if cmdline.split_whitespace().any(|w| w == "testtouch") {
        desktop.test_touch();
    }
    // Boot option "testcamera": a pretend USB camera for the Camera app.
    if cmdline.split_whitespace().any(|w| w == "testcamera") {
        uvc::add_test_camera();
    }
    // Boot option "testtouchpad": a pretend PS/2 touchpad's packets (moving, scrolling).
    if cmdline.split_whitespace().any(|w| w == "testtouchpad") {
        ps2::test_touchpad();
    }
    // Boot option "screentimetest": kids mode's screen time counts seconds, not minutes.
    if cmdline.split_whitespace().any(|w| w == "screentimetest") {
        desktop.fast_minutes = true;
    }
    // Boot option "selftest=rays": the 3D core's four-wide tree of boxes (with the processor's
    // vector instructions) against trying every triangle.
    if cmdline.split_whitespace().any(|w| w == "selftest=rays") {
        let (same, hits) = g3d::rt::check_tree(2000);
        kprintln!("selftest: rays {} ({} of 2000 rays found the same nearest triangle as trying every one; {} hit)", if same == 2000 && hits > 200 { "PASSED" } else { "FAILED" }, same, hits);
    }
    // Boot option "selftest=grain": the 3D core's grain filter, four pixels at a time with the
    // processor's vector instructions, against one at a time.
    if cmdline.split_whitespace().any(|w| w == "selftest=grain") {
        let worst = g3d::post::check_fours();
        kprintln!("selftest: grain {} (largest difference {:e})", if worst < 1e-5 { "PASSED" } else { "FAILED" }, worst);
    }
    // Boot option "selftest=experiments": the fluid and wave solvers and the pictures made
    // of them, with this processor's vector instructions.
    if cmdline.split_whitespace().any(|w| w == "selftest=experiments") {
        match lab::self_test() {
            Ok(what) => kprintln!("selftest: experiments PASSED ({})", what),
            Err(e) => kprintln!("selftest: experiments FAILED: {}", e),
        }
    }
    // Boot option "selftest=graphics": the graphics mathematics and where Theos uses it.
    if cmdline.split_whitespace().any(|w| w == "selftest=graphics") {
        match graphicstest::run() {
            Ok(what) => kprintln!("selftest: graphics PASSED ({})", what),
            Err(e) => kprintln!("selftest: graphics FAILED: {}", e),
        }
    }
    // Boot option "selftest=sound": the sound mathematics and the stage everything plays
    // through.
    if cmdline.split_whitespace().any(|w| w == "selftest=sound") {
        match soundfx::self_test() {
            Ok(what) => kprintln!("selftest: sound PASSED ({})", what),
            Err(e) => kprintln!("selftest: sound FAILED: {}", e),
        }
    }
    // Boot option "selftest=retouch": spots covered and blended in, dust filled, with this
    // processor's vector instructions.
    if cmdline.split_whitespace().any(|w| w == "selftest=retouch") {
        match retouch::self_test() {
            Ok(what) => kprintln!("selftest: retouch PASSED ({})", what),
            Err(e) => kprintln!("selftest: retouch FAILED: {}", e),
        }
    }
    // Boot option "selftest=people": each person's own notes, a photo as a picture, the PIN
    // after sleep.
    if cmdline.split_whitespace().any(|w| w == "selftest=people") {
        desktop.self_test_people();
    }
    // Boot option "selftest=kids": kids mode's lock on family files.
    if cmdline.split_whitespace().any(|w| w == "selftest=kids") {
        desktop.self_test_kids();
    }
    // Boot option "selftest=files" (with "unlock=<recovery key or password>"): every file on
    // every drive read and its CRC-32 logged, BitLocker volumes unlocked first.
    // ("selftest-delay=<seconds>": that long after start, for drives plugged in later.)
    if cmdline.split_whitespace().any(|w| w == "selftest=files") {
        let secret = cmdline.split_whitespace().find_map(|w| w.strip_prefix("unlock=")).unwrap_or("");
        *usb::FILES_TEST_SECRET.lock() = alloc::string::String::from(secret);
        let delay: u64 = cmdline.split_whitespace().find_map(|w| w.strip_prefix("selftest-delay=")).and_then(|s| s.parse().ok()).unwrap_or(0);
        usb::FILES_TEST_AT.store(TICKS.load(Relaxed) + delay * HZ + 1, Relaxed);
    }
    // Boot options "selftest=raid", "selftest=raidwrite": RAID volumes' files read (and
    // Theos storage set up on one, written and read back).
    if let Some(w) = cmdline.split_whitespace().find(|w| *w == "selftest=raid" || *w == "selftest=raidwrite") {
        desktop.self_test_raid(w == "selftest=raidwrite");
    }

    let mut buttons = 0u8;
    // Redraws, fast ones, drawing and sending time (us), since (us): logged while a video plays.
    let mut draw_stats = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut next_clock_check = 0u64;
    let mut next_traffic_log = TICKS.load(Relaxed) + 60 * HZ;
    let mut power_seen = 0u64;
    // The timer is set a tick ahead until this tick (something was just typed, moved or
    // drawn); after it, as far ahead as the desktop says nothing needs looking at.
    let mut lively_until = 0u64;
    loop {
        // Sleep until an interrupt (keyboard, mouse or the timer), without losing a wakeup
        // that arrives in between. The timer comes a tick from now while things are going
        // on, further ahead when they aren't (`Desktop::quiet_ticks`).
        // While photos are decoding, don't sleep: keep working between input events.
        cpu_irq::disable();
        if ps2::pending() || (desktop.busy() && !desktop.asleep()) {
            cpu_irq::enable();
        } else {
            let quiet = if TICKS.load(Relaxed) < lively_until { 1 } else { desktop.quiet_ticks() };
            interrupts::idle_for(quiet);
        }
        // The processor's speed for what comes next, from how busy this core has been.
        cpuspeed::turn();
        // A video may go on the display engine's overlay plane while the desktop is shown as
        // it is, on the one screen, and nothing reads the desktop's picture.
        intel::overlay_allow(second.is_none() && scale == 2 && lay.parts[0] == Some((0, 0, canvas.w, canvas.h)) && view.dst == (0, 0, screen.width, screen.height) && canvas.w == screen.width && canvas.h == screen.height && !desktop.picture_is_read());

        let now = TICKS.load(Relaxed);
        let mut redraw = false;
        let mut moved = false;
        // Only the window in front's inside needs drawing again if all that happened was plain
        // typing into it or the pointer moving or the wheel turning over it, and nothing else
        // on the screens changed (its fingerprint, `frame_key`, the same after as before).
        let frame_before = desktop.frame_key();
        let mut body_only = true;
        ps2::touch_tick();
        while let Some(ev) = ps2::pop() {
            // (Typing or moving: a tick at a time for the next second, and at full speed.)
            lively_until = now + HZ;
            cpuspeed::hurry();
            match ev {
                Event::Mouse { x, y, buttons: b, wheel } => {
                    // (Not while a button is held: that's dragging.)
                    if b == 0 && shake.feed(x, y, now) && desktop.settings().shake_find {
                        kprintln!("theos: the mouse was shaken (pointer shown big)");
                    }
                    body_only &= b == 0 && buttons == 0 && desktop.over_top_body(x, y) && desktop.over_top_body(mx, my);
                    redraw |= desktop.on_mouse(x, y, b, buttons, wheel, now);
                    buttons = b;
                    moved |= (x, y) != (mx, my);
                    mx = x;
                    my = y;
                }
                Event::Key(sc) => {
                    body_only &= desktop.plain_key(sc);
                    redraw |= desktop.on_key(sc);
                }
                Event::Media(m) => {
                    body_only = false;
                    redraw |= desktop.on_media(m);
                }
                Event::Pad { .. } | Event::Touch { .. } => body_only = false, // (turned into other events by pop)
            }
        }

        let ticked = desktop.tick(now);
        redraw |= ticked;
        body_only &= !ticked || desktop.tick_was_glide();
        if desktop.take_screen_refresh() {
            // The night light changed: everything goes to the screens again, warmer or not.
            screen.invalidate();
            if let Some(s2) = &second {
                s2.invalidate();
            }
            { redraw = true; body_only = false; }
        }
        aml::poll(now);
        // Touchpads and touch screens on I2C: started once the firmware's tables are read,
        // then asked for reports every tick.
        if let Some((devs, ctrls)) = aml::take_i2c() {
            i2chid::start(devs, ctrls);
        }
        i2chid::poll();
        // The power button (on laptops: sleep and wake) and a sleep button.
        let pressed = power::buttons(acpi.as_ref());
        if pressed & 1 != 0 {
            kprintln!("power: the power button was pressed");
            { let r = desktop.on_power_button(); redraw |= r; body_only &= !r; }
        }
        if pressed & 2 != 0 {
            { let r = desktop.on_media(hid::Media::Sleep); redraw |= r; body_only &= !r; }
        }
        if aml::version() != power_seen {
            power_seen = aml::version();
            cpuspeed::set_battery(aml::latest().is_some_and(|p| p.on_battery()));
            { let r = desktop.set_power(aml::latest(), now); redraw |= r; body_only &= !r; }
        }
        if crash_test && now >= crash_at {
            // Boot option "crashtest": show the crash screen on purpose (for checking it works).
            panic!("crash test requested on the boot command line");
        }

        if engines_confirm_at.is_some_and(|t| now >= t) {
            engines_confirm_at = None;
            desktop.set_engines_mark(intelgt::mark(2));
            kprintln!("intelgt: the graphics chip's engines got through their trial");
        }
        if idle_confirm_at.is_some_and(|t| now >= t) {
            idle_confirm_at = None;
            desktop.set_deep_idle_mark(2);
            kprintln!("cpu: deep idle works here");
        }
        if now >= next_traffic_log {
            next_traffic_log = now + 60 * HZ;
            // (What the processor drew over the last minute, to see what idling costs.)
            kprintln!("cpu: {}", cpu::describe_sample(&cpu::sample()));
            if let Some(c) = cpuspeed::choices() {
                kprintln!("speed: {}", c);
            }
            #[cfg(target_arch = "x86_64")]
            if let Some(i) = cpu::idle_report() {
                kprintln!("cpu: {}", i);
            }
            if let Some(g) = intelgt::idle_line() {
                kprintln!("intelgt: {}", g);
            }
            let (wakes, long) = interrupts::timer_wakes();
            kprintln!("timer: woke the processor {} times in the last minute ({} with a steady tick); set further ahead than a tick {} times", wakes, 60 * HZ, long);
            let (sent, full) = screen.traffic();
            if full > 0 {
                kprintln!("display: sent {} of {} pixels to the screen ({}%)", sent, full, sent * 100 / full);
            }
        }
        if now >= next_clock_check {
            next_clock_check = now + HZ;
            let (hh, mm, _) = rtc::time();
            { let r = desktop.set_clock(hh, mm); redraw |= r; body_only &= !r; }
            { let r = desktop.set_date(rtc::date()); redraw |= r; body_only &= !r; }
            // A monitor lit after the desktop started, on another core (a laptop's second
            // NVIDIA chip is started from its VBIOS then): the desktop spreads onto it.
            if nvidia::evo::take_fresh() && second.is_none() && !no_light && desktop.settings().screens != 2 {
                if let Some(found) = display::lit_monitor() {
                    cursor.hide(&screen);
                    second = Some(use_second(found, false));
                    let (old, at) = (lay, ps2::mouse_pos());
                    lay = spread(&mut desktop, &mut canvas, (lw, lh), second.as_ref(), scale);
                    carry_pointer(&old, &lay, at);
                    blank_unused(&lay, &screen, view.dst, second.as_ref());
                    (mx, my) = ps2::mouse_pos();
                    cursor.set_zoom(lay.cursor_zoom(0, &screen, view.dst));
                    if let Some(s2) = &second {
                        cursor2.set_zoom(lay.cursor_zoom(1, s2, full_of(s2)));
                    }
                    { redraw = true; body_only = false; }
                }
            }
        }

        match desktop.take_request() {
            Some(PowerRequest::Rescale) => {
                // Text size, resolution or how the screens are used changed: lay the desktop
                // out again.
                cursor.hide(&screen);
                if let Some(s2) = &second {
                    cursor2.hide(s2);
                }
                let s = desktop.settings();
                view = apply_view(&mut screen, (w, h), s.resolution);
                scale = s.scale();
                (lw, lh) = view.logical(scale);
                desktop.set_screen(view.res);
                // Both screens wanted, and a monitor waiting that wasn't lit at start.
                if second.is_none() && s.screens != 2 && !no_light && light_tries < 2 && display::waiting_monitor().is_some() {
                    light_tries += 1;
                    kprintln!("theos: {}", display::light_waiting());
                    second = display::lit_monitor().map(|found| use_second(found, false));
                    hda::choose(s.sound_out);
                }
                let (old, at) = (lay, ps2::mouse_pos());
                lay = spread(&mut desktop, &mut canvas, (lw, lh), second.as_ref(), scale);
                carry_pointer(&old, &lay, at);
                blank_unused(&lay, &screen, view.dst, second.as_ref());
                (mx, my) = ps2::mouse_pos();
                cursor.set_zoom(lay.cursor_zoom(0, &screen, view.dst));
                if let Some(s2) = &second {
                    cursor2.set_zoom(lay.cursor_zoom(1, s2, full_of(s2)));
                }
                kprintln!("theos: display {}x{}, desktop {}x{} (scale {}%)", view.res.0, view.res.1, lay.w, lay.h, scale * 50);
                { redraw = true; body_only = false; }
            }
            Some(PowerRequest::DeepSleep) => {
                cursor.hide(&screen);
                screen.clear();
                if let Some(a) = acpi.as_ref() {
                    let slept = deep_sleep(&mut desktop, a);
                    // The screen: QEMU's graphics forgot their mode; Intel's are lit again
                    // by the driver.
                    if display::vbe_present() {
                        let r = display::vbe_switch(view.res.0 as u32, view.res.1 as u32);
                        kprintln!("display: {}x{} again after sleep: {}", view.res.0, view.res.1, if r.is_some() { "ok" } else { "the card refused" });
                    }
                    let back = !slept || intel::after_sleep();
                    if slept {
                        intelgt::after_sleep();
                        cpuspeed::after_sleep();
                    }
                    if !back {
                        // The panel stayed dark: keep the log on the stick, then start again
                        // (nothing on screen could be used anyway).
                        kprintln!("sleep: the screen didn't come back; saving the log and restarting");
                        desktop.save_diagnostics();
                        power::restart(acpi.as_ref());
                    }
                    ps2::set_leds(0);
                    desktop.mark_deep_sleep(false);
                    // The screen's memory was lost: send all of it, not just what changed.
                    screen.clear();
                    screen.invalidate();
                    if let Some(s2) = &second {
                        s2.invalidate();
                    }
                    desktop.wake(if slept { "deep sleep ended" } else { "deep sleep didn't happen" });
                }
                { redraw = true; body_only = false; }
            }
            #[cfg(not(target_arch = "x86_64"))]
            Some(PowerRequest::Hibernate) => {}
            #[cfg(target_arch = "x86_64")]
            Some(PowerRequest::Hibernate) => {
                cursor.hide(&screen);
                let notice = |line: &str| message(&screen, view.logical(scale), scale, view.dst, "Hibernating...", line);
                notice("Saving everything that's open");
                let fb = [memory::phys_of(screen.base_addr() as *const u8), screen.width as u64, screen.height as u64, screen.pitch() as u64];
                let outcome = match acpi.as_ref() {
                    Some(a) => hibernate_now(&mut desktop, a, fb, &notice),
                    None => Err(alloc::string::String::from("This computer can't be switched off by Theos")),
                };
                match outcome {
                    Ok(()) => {
                        // Back, on another day perhaps: as after deep sleep.
                        if display::vbe_present() {
                            let _ = display::vbe_switch(view.res.0 as u32, view.res.1 as u32);
                        }
                        if !intel::after_sleep() {
                            kprintln!("hibernate: the screen didn't come back; saving the log and restarting");
                            desktop.save_diagnostics();
                            power::restart(acpi.as_ref());
                        }
                        intelgt::after_sleep();
                        cpuspeed::after_sleep();
                        // The blitter's way to the screen is checked afresh, as at start (a
                        // strip copied both ways): the processor draws if it doesn't hold.
                        match intelgt::screen_target(memory::phys_of(screen.base_addr() as *const u8), screen.base_addr(), screen.width, screen.height, screen.pitch()) {
                            Some(t) => screen.set_engine(t),
                            None => screen.no_engine(),
                        }
                        ps2::set_leds(0);
                        desktop.back_from_hibernation();
                    }
                    Err(why) => {
                        kprintln!("hibernate: didn't happen: {}", why);
                        desktop.say(&alloc::format!("Hibernate didn't happen: {}", why));
                    }
                }
                screen.clear();
                screen.invalidate();
                if let Some(s2) = &second {
                    s2.invalidate();
                }
                { redraw = true; body_only = false; }
            }
            Some(req @ (PowerRequest::ShutDown | PowerRequest::Restart)) => {
                // Switched off in the ordinary way while deep idle was still on trial: that
                // says nothing against it, so the next start tries again.
                if idle_confirm_at.take().is_some() {
                    desktop.set_deep_idle_mark(0);
                }
                if engines_confirm_at.take().is_some() {
                    desktop.set_engines_mark(intelgt::mark(0));
                }
                cursor.hide(&screen);
                let shutting = req == PowerRequest::ShutDown;
                let say = |title: &str, line: &str| {
                    message(&screen, view.logical(scale), scale, view.dst, title, line);
                    if let Some(s2) = &second {
                        message(s2, (s2.width * 2 / scale as usize, s2.height * 2 / scale as usize), scale, full_of(s2), title, line);
                    }
                };
                say(if shutting { "Turning off..." } else { "Restarting..." }, "");
                // The session's log stays on the stick (LASTLOG.TXT), for looking at later.
                desktop.save_last_log();
                // A RAID volume that was written to is marked clean before the power goes.
                library::Storage::settle_raid(0, true);
                if shutting {
                    desktop.prepare_power_off();
                    power::shutdown(acpi.as_ref());
                    // Still here: the PC didn't switch itself off.
                    say("It's now safe to turn off your computer.", "Hold the power button for a few seconds.");
                    halt();
                }
                power::restart(acpi.as_ref());
            }
            None => {}
        }

        if second.is_none() {
            // A monitor plugged into the Intel graphics' HDMI or VGA socket since start: lit
            // straight away (unless Settings say to use the main screen only).
            if intel::plugged_in(cpu::now_us()) && !no_light && desktop.settings().screens != 2 {
                kprintln!("theos: a monitor was plugged in; {}", intel::light_second());
            }
            // A monitor lit from the diagnostics, or just now (or the test one): the desktop
            // spreads onto it once its test picture has shown for 3 seconds.
            if let Some(found) = second_test.or_else(display::lit_monitor) {
                let lit = *second_lit_at.get_or_insert(now);
                if now >= lit + 3 * HZ {
                    cursor.hide(&screen);
                    let s2 = use_second(found, second_test.is_some());
                    // Its sound may be the one chosen.
                    hda::choose(desktop.settings().sound_out);
                    let (old, at) = (lay, ps2::mouse_pos());
                    lay = spread(&mut desktop, &mut canvas, (lw, lh), Some(&s2), scale);
                    carry_pointer(&old, &lay, at);
                    blank_unused(&lay, &screen, view.dst, Some(&s2));
                    (mx, my) = ps2::mouse_pos();
                    cursor.set_zoom(lay.cursor_zoom(0, &screen, view.dst));
                    cursor2.set_zoom(lay.cursor_zoom(1, &s2, full_of(&s2)));
                    // With the pointer on its own plane, the second monitor Theos lit can be
                    // shown from two pictures in turn (nothing drawn straight to it then).
                    if cursor2.use_hardware(&s2, 1) {
                        if let Some((back, front)) = intel::second_flip() {
                            s2.set_flip(back as *mut u8, 1, front as *mut u8, intel::flip_show, intel::flip_wait);
                        }
                    }
                    second = Some(s2);
                    { redraw = true; body_only = false; }
                }
            }
        }
        // The video player: when only its picture or controls changed and nothing covers them,
        // just that area is drawn and sent.
        let video = desktop.tick_videos(now);
        let area = if video && !redraw { desktop.video_dirty() } else { None };
        { let r = video; redraw |= r; body_only &= !r; }
        // (Only the window in front's inside: drawn and sent alone.)
        let t_body = cpu::now_us();
        let area = if area.is_none() && redraw && body_only && desktop.frame_key() == frame_before { desktop.draw_top_body(&mut canvas).map(|r| (r, true)) } else { area.map(|r| (r, false)) };
        if redraw {
            // (Something moving on the screen is looked after a tick at a time.)
            lively_until = lively_until.max(now + 30);
            let t0 = if matches!(area, Some((_, true))) { t_body } else { cpu::now_us() };
            match area {
                Some((_, true)) => {}
                Some(_) => desktop.draw_fast(&mut canvas),
                None => desktop.draw(&mut canvas),
            }
            let area = area.map(|(r, _)| r);
            // Settings > Appearance > Colours: the whole picture (or the part redrawn).
            canvas.filter(desktop.settings().filter(), area);
            let t1 = cpu::now_us();
            cursor.hide(&screen);
            if let Some(s2) = &second {
                cursor2.hide(s2);
            }
            present_all(&canvas, &lay, scale, &screen, view.dst, second.as_ref(), area, &mut changes);
            let t2 = cpu::now_us();
            // Once: how long a redraw takes with the Applications menu's frosted glass open.
            static MENU_TIMED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
            if area.is_none() && desktop.menu_open() && !MENU_TIMED.swap(true, Relaxed) {
                kprintln!("display: a redraw with the Applications menu open took {} ms ({} ms sending)", (t1 - t0) / 1000, (t2 - t1) / 1000);
            }
            // While a video plays: how long drawing and sending take, every 10 seconds.
            draw_stats.0 += 1;
            draw_stats.1 += area.is_some() as u64;
            draw_stats.2 += t1 - t0;
            draw_stats.3 += t2 - t1;
            if !desktop.video_playing() {
                draw_stats = (0, 0, 0, 0, t2);
            } else if t2 >= draw_stats.4 + 10_000_000 {
                let n = draw_stats.0.max(1);
                kprintln!(
                    "display: last 10 s of video: {} redraws ({} just the video), drawing {} ms and sending {} ms each",
                    draw_stats.0, draw_stats.1, draw_stats.2 / n / 1000, draw_stats.3 / n / 1000
                );
                draw_stats = (0, 0, 0, 0, t2);
            }
        }
        // The Recording Studio takes what changed of the screen, when it wants a picture.
        {
            let (x, y, w, h) = lay.parts[lay.main].unwrap_or((0, 0, lay.w, lay.h));
            desktop.after_frame(&canvas, gfx::Rect::new(x as i32, y as i32, w as i32, h as i32), (mx, my), &changes, cpu::now_us());
            changes.clear();
        }
        let st = desktop.settings();
        // The magnifier: a lens around the pointer, redrawn when anything under it changes or
        // the pointer moves; where it was is put back first.
        let zoom = settings::MAGNIFIER[st.magnifier].1;
        if redraw || moved || zoom != lens_zoom {
            if let Some((k, old)) = lens.take() {
                cursor.hide(&screen);
                if let Some(s2) = &second {
                    cursor2.hide(s2);
                }
                let s: &Screen = if k == 0 { &screen } else { second.as_ref().unwrap_or(&screen) };
                s.forget(old);
                present_all(&canvas, &lay, scale, &screen, view.dst, second.as_ref(), Some(gfx::Rect::new(old.0 as i32, old.1 as i32, old.2 as i32, old.3 as i32)), &mut changes);
                moved = true;
            }
            if zoom > 1 && !desktop.hide_pointer() {
                cursor.hide(&screen);
                if let Some(s2) = &second {
                    cursor2.hide(s2);
                }
                lens = draw_lens(&canvas, &lay, &screen, view.dst, second.as_ref(), mx, my, zoom);
                moved = true;
            }
            lens_zoom = zoom;
        }
        // The pointer's size and colour (Settings > Mouse), bigger for a moment after a shake.
        let boost = if st.shake_find { shake.boost(now) } else { 0 };
        let look = cursor::Look { size: settings::POINTER_SIZES[st.pointer].1 + boost, dark: st.pointer_dark };
        if look != cursor.look() {
            cursor.hide(&screen);
            cursor.set_look(look);
            if let Some(s2) = &second {
                cursor2.hide(s2);
            }
            cursor2.set_look(look);
            moved = true;
        }
        if (redraw || moved) && !desktop.hide_pointer() {
            // A double arrow over a window's edge or corner (drag it to change the size).
            let shape = desktop.pointer_shape(mx, my);
            cursor.set_shape(shape);
            cursor2.set_shape(shape);
            place_pointer(&mut cursor, &screen, &lay, 0, mx, my, view.dst);
            if let Some(s2) = &second {
                place_pointer(&mut cursor2, s2, &lay, 1, mx, my, full_of(s2));
            }
        }
    }
}

/// A memory put aside by Hibernate, if Theos storage holds one: read back and carried on
/// from (this doesn't return then). Otherwise None, or why the one there wasn't used (it's
/// then marked used, so it isn't tried at every start).
#[cfg(target_arch = "x86_64")]
fn come_back(storage: &mut library::Storage, usb: &mut usb::Usb, screen: &Screen) -> Option<&'static str> {
    let file = storage.root_entry(usb, hibernate::FILE)?;
    let cluster = storage.cluster_bytes().max(4096) as usize;
    let mut first = storage.read_part(usb, &file, 0, cluster).ok().filter(|f| f.len() == cluster)?;
    if !hibernate::waiting(&first) {
        // (One that was used, or never finished: its room is given back.)
        let _ = storage.remove_root_file(usb, hibernate::FILE);
        return None;
    }
    kprintln!("hibernate: a saved memory is waiting in {} ({} MiB)", hibernate::FILE, file.size >> 20);
    bootscreen::step(screen, 82, 86, "Picking up where you left off...");
    let t0 = cpu::now_us();
    let same = hibernate::Same { screen: [memory::phys_of(screen.base_addr() as *const u8), screen.width as u64, screen.height as u64, screen.pitch() as u64], disk: storage.mark(usb) };
    let head = first.clone();
    let loaded = hibernate::load(&head, same, &mut |at, into| match storage.read_part(usb, &file, at, into.len()) {
        Ok(v) if v.len() == into.len() => {
            into.copy_from_slice(&v);
            true
        }
        _ => false,
    });
    // Used, whichever way: it's never tried twice.
    let used = hibernate::used_up(&head);
    first[..used.len()].copy_from_slice(&used);
    let marked = storage.overwrite_part(usb, &file, 0, &first).is_ok();
    match loaded {
        Ok(l) if marked => {
            kprintln!("hibernate: {} MiB read back in {} ms; carrying on from where Theos was {} s ago", l.pages * 4096 >> 20, (cpu::now_us() - t0) / 1000, (rtc::unix_seconds() as u64).saturating_sub(l.when));
            usb.shutdown();
            smp::reset_others();
            cpu_irq::disable();
            pci::quiet_all();
            hibernate::enter(l)
        }
        Ok(_) => {
            kprintln!("hibernate: the file couldn't be marked used; starting afresh");
            Some("its file couldn't be written to")
        }
        Err(why) => {
            kprintln!("hibernate: not carried on from: {}", why);
            let _ = storage.remove_root_file(usb, hibernate::FILE);
            Some(why)
        }
    }
}

/// Hibernate: the file made ready, everything quiet as for deep sleep, memory put aside,
/// then awake again to write it into the file and switch off. Ok(()) is what the next start
/// returns here with, having put the memory back; Err is why it didn't happen now.
#[cfg(target_arch = "x86_64")]
fn hibernate_now(desktop: &mut Desktop, acpi: &power::Acpi, screen: [u64; 4], notice: &dyn Fn(&str)) -> Result<(), alloc::string::String> {
    use alloc::string::String;
    let t0 = cpu::now_us();
    // The file first, and the log (nothing may be written to Theos storage after the copy:
    // its bookkeeping must be as the saved memory knows it).
    let room = hibernate::room_needed();
    let file = desktop.hibernate_file(room)?;
    desktop.save_last_log();
    let mut aside = hibernate::Aside::new(room).ok_or_else(|| alloc::format!("{} of memory would have to be free to save the rest", disk::human(room)))?;
    let same = hibernate::Same { screen, disk: desktop.storage_mark() };
    // (The firmware starts the screen at its own brightness: put back afterwards.)
    let brightness = backlight::get();
    desktop.prepare_deep_sleep();
    intel::before_sleep();
    let mut taken: Option<Result<usize, &'static str>> = Some(Err("a core was still busy"));
    if smp::park_all(3000) {
        pci::save_all();
        cpu_irq::disable();
        // (Returns twice: now, with the copy made; and when the next start has put the
        // memory back, with None.)
        taken = sleep::checkpoint(|| hibernate::copy(&mut aside, same));
        interrupts::resume();
        pci::restore_all();
        power::after_wake(acpi);
        cpu_irq::enable();
    }
    smp::restart_all();
    desktop.after_deep_sleep();
    match taken {
        None => {
            kprintln!("hibernate: back (devices ready again)");
            if let Some(b) = brightness {
                backlight::set(b);
            }
            // (Its file's room is given back, now that things may be written again.)
            desktop.forget_hibernate();
            Ok(())
        }
        Some(Err(why)) => Err(String::from(why)),
        Some(Ok(len)) => {
            kprintln!("hibernate: {} MiB put aside in {} ms; writing it to {}", len >> 20, (cpu::now_us() - t0) / 1000, hibernate::FILE);
            let image = aside.image(len);
            if !desktop.write_hibernate(&file, image, &mut |pc| notice(&alloc::format!("Saving everything that's open: {}%", pc))) {
                return Err(String::from("its file couldn't be written"));
            }
            kprintln!("hibernate: written in {} ms altogether; switching off", (cpu::now_us() - t0) / 1000);
            notice("Turning off");
            desktop.prepare_power_off();
            power::shutdown(Some(acpi));
            Err(String::from("the computer didn't switch itself off (it's saved: switch it off by hand)"))
        }
    }
}

/// Deep sleep (S3): devices stopped, the other cores parked, the firmware's `_PTS`, then sleep;
/// on waking, interrupts, PCI devices, the other cores, the firmware's `_WAK` and the devices
/// again. True if the computer really slept.
fn deep_sleep(desktop: &mut Desktop, acpi: &power::Acpi) -> bool {
    let t0 = cpu::now_us();
    // Scroll Lock alone while getting ready: real sleep switches the keyboard off, so if it's
    // still lit with the screen dark, Theos stuck before sleeping (in `_PTS`, say).
    ps2::set_leds(1);
    desktop.mark_deep_sleep(true);
    desktop.prepare_deep_sleep();
    intel::before_sleep();
    aml::sleep_method("_PTS", 3);
    let parked = smp::park_all(3000);
    let mut slept = false;
    if parked {
        pci::save_all();
        cpu_irq::disable();
        kprintln!("sleep: going into deep sleep");
        match sleep::suspend(acpi) {
            Ok(()) => slept = true,
            Err(e) => kprintln!("sleep: {}", e),
        }
        // Waking, step by step on the keyboard's lights (nothing else shows yet): Caps Lock,
        // then Num Lock, then Scroll Lock; all off once the screen is back.
        ps2::set_leds(4);
        interrupts::resume();
        pci::restore_all();
        power::after_wake(acpi);
        cpu_irq::enable();
        kprintln!("sleep: {} (the first core is back)", if slept { "awake from deep sleep" } else { "deep sleep didn't happen" });
    } else {
        kprintln!("sleep: a core is still busy; no deep sleep");
    }
    smp::restart_all();
    aml::sleep_method("_WAK", 3);
    ps2::set_leds(6);
    desktop.after_deep_sleep();
    ps2::set_leds(7);
    kprintln!("sleep: devices ready again ({} ms)", (cpu::now_us() - t0) / 1000);
    slept
}

/// Boot option "res=WxH": show the desktop at that size this time, whatever the settings say
/// (for tests: QEMU's ARM machine is sized this way past what its firmware offers).
fn boot_resolution() -> Option<(u32, u32)> {
    let c = EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok())?;
    let v = c.split_whitespace().find_map(|w| w.strip_prefix("res="))?;
    let (a, b) = v.split_once('x')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// A word on the kernel command line (boot options, mostly for testing).
fn boot_option(name: &str) -> bool {
    EXECUTABLE_CMDLINE_REQUEST.get_response().and_then(|r| r.cmdline().to_str().ok()).is_some_and(|c| c.split_whitespace().any(|w| w == name))
}

/// The second monitor (the NVIDIA driver's, or the test one: CPU address, width, height,
/// bytes a row), cleared, ready for the desktop.
fn use_second(found: (u64, u32, u32, u32), test: bool) -> Screen {
    let (virt, w2, h2, pitch2) = found;
    let s2 = Screen::raw(virt as *mut u8, w2 as usize, h2 as usize, pitch2 as usize, (16, 8, 0));
    s2.clear();
    let name = if test { String::from("Test screen") } else { display::lit_name().unwrap_or_else(|| String::from("Second monitor")) };
    kprintln!("theos: second monitor \"{}\" ({}x{}): showing the desktop", name, w2, h2);
    display::set_second(name, (w2, h2));
    s2
}

/// All of a screen.
fn full_of(s: &Screen) -> (usize, usize, usize, usize) {
    (0, 0, s.width, s.height)
}

/// How the desktop is spread over the screens.
#[derive(Clone, Copy)]
struct Layout {
    /// The whole desktop (the canvas), in desktop pixels.
    w: usize,
    h: usize,
    /// What each screen shows (x, y, w, h in the desktop): [0] the screen the PC started on,
    /// [1] the second monitor. None: nothing (it's black).
    parts: [Option<(usize, usize, usize, usize)>; 2],
    /// The main screen (0 or 1): the dock, the clock, new windows.
    main: usize,
    /// Both screens show all of the desktop (the other one scaled to fit).
    mirror: bool,
}

impl Layout {
    /// `one`, `two`: the screens' sizes in desktop pixels (`two`: None without a second).
    fn new(s: &Settings, one: (usize, usize), two: Option<(usize, usize)>) -> Layout {
        let Some(two) = two else {
            return Layout { w: one.0, h: one.1, parts: [Some((0, 0, one.0, one.1)), None], main: 0, mirror: false };
        };
        let main = s.main_screen.min(1);
        if s.screens == 0 {
            let ((w, h), [p1, p2]) = s.arrange(one, two);
            return Layout { w, h, parts: [Some(p1), Some(p2)], main, mirror: false };
        }
        // Mirror, or the main screen only: the desktop is the main screen's size.
        let (w, h) = if main == 0 { one } else { two };
        let mut parts = [None, None];
        parts[main] = Some((0, 0, w, h));
        if s.screens == 1 {
            parts[1 - main] = Some((0, 0, w, h));
        }
        Layout { w, h, parts, main, mirror: s.screens == 1 }
    }

    /// The screens as the desktop sees them (which monitor, where), and the main one's index.
    fn desktop_screens(&self) -> (alloc::vec::Vec<(usize, gfx::Rect)>, usize) {
        let rect = |p: (usize, usize, usize, usize)| gfx::Rect::new(p.0 as i32, p.1 as i32, p.2 as i32, p.3 as i32);
        match self.parts {
            [Some(a), Some(b)] if !self.mirror => (alloc::vec![(0, rect(a)), (1, rect(b))], self.main),
            _ => (alloc::vec![(self.main, rect((0, 0, self.w, self.h)))], 0),
        }
    }

    /// Where on screen `k` its part goes: `full` (all of it; for the first screen, the place
    /// the resolution setting gives), or scaled to fit when it mirrors the main screen.
    fn dst(&self, k: usize, s: &Screen, full: (usize, usize, usize, usize)) -> (usize, usize, usize, usize) {
        if self.mirror && k != self.main {
            s.fit(self.w, self.h)
        } else {
            full
        }
    }

    /// Where the desktop point (x, y) shows on screen `k` (its part shown in `dst`), if it does.
    fn pointer_on(&self, k: usize, x: i32, y: i32, dst: (usize, usize, usize, usize)) -> Option<(usize, usize)> {
        let (px, py, pw, ph) = self.parts[k]?;
        let (x, y) = (x as i64 - px as i64, y as i64 - py as i64);
        if x < 0 || y < 0 || x >= pw as i64 || y >= ph as i64 {
            return None;
        }
        Some((dst.0 + x as usize * dst.2 / pw, dst.1 + y as usize * dst.3 / ph))
    }

    /// A bigger pointer on a screen that enlarges the desktop 1.5 times or more.
    fn cursor_zoom(&self, k: usize, s: &Screen, full: (usize, usize, usize, usize)) -> usize {
        match self.parts[k] {
            Some(p) if self.dst(k, s, full).2 * 2 >= p.2 * 3 => 2,
            _ => 1,
        }
    }

    /// The middle of the main screen.
    fn main_centre(&self) -> (i32, i32) {
        let (x, y, w, h) = self.parts[self.main].unwrap_or((0, 0, self.w, self.h));
        ((x + w / 2) as i32, (y + h / 2) as i32)
    }

    /// The screen showing the desktop point (x, y) (the main one if both do), and where on it.
    fn locate(&self, x: i32, y: i32) -> Option<(usize, i64, i64, usize, usize)> {
        [self.main, 1 - self.main].into_iter().find_map(|k| {
            let (px, py, pw, ph) = self.parts[k]?;
            let (dx, dy) = (x as i64 - px as i64, y as i64 - py as i64);
            (dx >= 0 && dy >= 0 && dx < pw as i64 && dy < ph as i64).then_some((k, dx, dy, pw, ph))
        })
    }
}

/// Spread the desktop over the screens as Settings say: a new canvas, the desktop's screens,
/// where the pointer can go. `one`: the first screen's size in desktop pixels.
fn spread(desktop: &mut Desktop, canvas: &mut Canvas, one: (usize, usize), second: Option<&Screen>, scale: u32) -> Layout {
    let s = desktop.settings();
    let two = second.map(|s2| (layout_len(s2.width, scale), layout_len(s2.height, scale)));
    let lay = Layout::new(&s, one, two);
    // At a larger text size the canvas is the screens' own pixels and the desktop is drawn
    // onto it in layout pixels (`Canvas::scale`): words and shapes sharp, as at normal size.
    *canvas = if native(scale) { Canvas::with_scale(device_len(lay.w, scale), device_len(lay.h, scale), scale) } else { Canvas::new(lay.w, lay.h) };
    let (screens, main) = lay.desktop_screens();
    let rects: alloc::vec::Vec<(i32, i32, i32, i32)> = screens.iter().map(|(_, r)| (r.x, r.y, r.w, r.h)).collect();
    desktop.set_layout(lay.w, lay.h, screens, main);
    ps2::set_area(lay.w, lay.h, &rects);
    if second.is_some() {
        kprintln!(
            "theos: screens: {}, main screen {}, desktop {}x{}, first {:?}, second {:?}",
            settings::SCREENS[s.screens.min(2)], lay.main + 1, lay.w, lay.h, lay.parts[0], lay.parts[1]
        );
    }
    lay
}

/// After the layout changed: the pointer (at `at` before the change) stays at the same place
/// on the same screen, or goes to the middle of the main one if that screen shows nothing now.
fn carry_pointer(old: &Layout, new: &Layout, at: (i32, i32)) {
    let (x, y) = at;
    let to = old.locate(x, y).and_then(|(k, dx, dy, w, h)| {
        let (px, py, pw, ph) = new.parts[k]?;
        Some(((px as i64 + dx * pw as i64 / w.max(1) as i64) as i32, (py as i64 + dy * ph as i64 / h.max(1) as i64) as i32))
    });
    let (x, y) = to.unwrap_or_else(|| new.main_centre());
    ps2::warp(x, y);
}

/// Black on a screen that shows nothing (the other one, with "Main screen only"), and around
/// the picture on one that shows it smaller (mirroring a screen of another shape).
fn blank_unused(lay: &Layout, screen: &Screen, first_full: (usize, usize, usize, usize), second: Option<&Screen>) {
    if lay.parts[0].is_none() || lay.dst(0, screen, first_full) != first_full {
        screen.clear();
    }
    if let Some(s2) = second {
        if lay.parts[1].is_none() || lay.dst(1, s2, full_of(s2)) != full_of(s2) {
            s2.clear();
        }
    }
}

/// Put each screen's part of the desktop on it (when only `area` of the desktop changed, only
/// that is looked at).
/// Both screens: each sends what changed of its part. The first marks what it found in
/// `changes`; the second does too when it shows another part (extended), or, showing the
/// same (mirrored), looks only where the first found changes.
#[allow(clippy::too_many_arguments)]
fn present_all(canvas: &Canvas, lay: &Layout, scale: u32, screen: &Screen, first_full: (usize, usize, usize, usize), second: Option<&Screen>, area: Option<gfx::Rect>, changes: &mut math::diff::TileMap) {
    use screen::Track;
    // (A canvas at the screens' own pixels: the layout's parts and areas are mapped onto it,
    // each part no bigger than its screen, and it's sent as it is.)
    let on_canvas = canvas.scale != 2;
    let area = area.map(|a| if on_canvas { canvas.device_rect(a) } else { a });
    let area = area.map(|a| (a.x.max(0) as usize, a.y.max(0) as usize, a.w.max(0) as usize, a.h.max(0) as usize));
    let part = |k: usize, dst: (usize, usize, usize, usize)| -> Option<(usize, usize, usize, usize)> {
        let p = lay.parts[k]?;
        if !on_canvas {
            return Some(p);
        }
        let d = canvas.device_rect(gfx::Rect::new(p.0 as i32, p.1 as i32, p.2 as i32, p.3 as i32));
        let (x, y) = (d.x.max(0) as usize, d.y.max(0) as usize);
        let (mut w, mut h) = ((d.w.max(0) as usize).min(canvas.w - x.min(canvas.w)), (d.h.max(0) as usize).min(canvas.h - y.min(canvas.h)));
        if !(lay.mirror && k != lay.main) {
            (w, h) = (w.min(dst.2), h.min(dst.3));
        }
        Some((x, y, w, h))
    };
    let scale = if on_canvas { 2 } else { scale };
    let dst0 = lay.dst(0, screen, first_full);
    let first = part(0, dst0);
    if let Some(p) = first {
        screen.present_tracked(canvas, p, scale, dst0, area, Track::Mark(changes));
    }
    if let Some(s2) = second {
        let dst1 = lay.dst(1, s2, full_of(s2));
        if let Some(p) = part(1, dst1) {
            let track = if first == Some(p) { Track::Hint(changes) } else { Track::Mark(changes) };
            s2.present_tracked(canvas, p, scale, dst1, area, track);
        }
    }
}

/// Settings > Size's larger sizes drawn at the screens' own pixels (`Canvas::scale`); boot
/// option "oldscale": drawn small and enlarged, as before.
static NATIVE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

fn native(scale: u32) -> bool {
    scale != 2 && NATIVE.load(Relaxed)
}

/// A screen's length in layout pixels at `scale` halves (rounded up when the canvas is the
/// screen's own pixels, so it covers the screen to its last pixel).
fn layout_len(len: usize, scale: u32) -> usize {
    if native(scale) { (len * 2).div_ceil(scale as usize) } else { len * 2 / scale as usize }
}

/// A length in layout pixels as device pixels at `scale` halves (`math::geom::Units::px`).
fn device_len(len: usize, scale: u32) -> usize {
    (len * scale as usize + 1) / 2
}

/// The magnifier's lens: the desktop around the pointer, enlarged `zoom` times, in a framed
/// box centred on the pointer on the screen it's on. Returns that screen and the part of the
/// canvas the box covers (to put back when it moves).
#[allow(clippy::too_many_arguments)]
fn draw_lens(canvas: &Canvas, lay: &Layout, screen: &Screen, first_full: (usize, usize, usize, usize), second: Option<&Screen>, mx: i32, my: i32, zoom: usize) -> Option<(usize, (usize, usize, usize, usize))> {
    for k in 0..2 {
        let s = if k == 0 { screen } else { second? };
        let dst = lay.dst(k, s, if k == 0 { first_full } else { full_of(s) });
        let Some((sx, sy)) = lay.pointer_on(k, mx, my, dst) else { continue };
        let (px, py, pw, ph) = lay.parts[k]?;
        // The box: two fifths of the screen wide, two sevenths high.
        let (bw, bh) = ((s.width * 2 / 5).max(320).min(s.width), (s.height * 2 / 7).max(200).min(s.height));
        let bx = sx.saturating_sub(bw / 2).min(s.width - bw);
        let by = sy.saturating_sub(bh / 2).min(s.height - bh);
        // Canvas pixels per screen pixel, in 1/256ths, divided by the zoom.
        let step_x = (pw * 256 / dst.2.max(1)) / zoom;
        let step_y = (ph * 256 / dst.3.max(1)) / zoom;
        let border = 4;
        let mut row = alloc::vec![0u32; bw];
        for y in 0..bh {
            for (x, p) in row.iter_mut().enumerate() {
                *p = if x < border || y < border || x >= bw - border || y >= bh - border {
                    // A dark frame with a light inner line.
                    if x == border - 1 || y == border - 1 || x == bw - border || y == bh - border { 0xFFFFFF } else { 0x202830 }
                } else {
                    // Smoothly enlarged (each pixel blended from the four nearest).
                    let fx = (mx as i64 * 256 + (x as i64 + bx as i64 - sx as i64) * step_x as i64).clamp(px as i64 * 256, ((px + pw) as i64 - 1) * 256);
                    let fy = (my as i64 * 256 + (y as i64 + by as i64 - sy as i64) * step_y as i64).clamp(py as i64 * 256, ((py + ph) as i64 - 1) * 256);
                    // (On a canvas at the screen's own pixels, its pixels for the layout's place.)
                    let (fx, fy) = (fx * canvas.scale as i64 / 2, fy * canvas.scale as i64 / 2);
                    let (x0, y0) = (((fx >> 8) as usize).min(canvas.w - 1), ((fy >> 8) as usize).min(canvas.h - 1));
                    let (x1, y1) = ((x0 + 1).min(canvas.w - 1), (y0 + 1).min(canvas.h - 1));
                    let (wx, wy) = ((fx & 255) as u32, (fy & 255) as u32);
                    let lerp = |a: u32, b: u32, w: u32| -> u32 {
                        let rb = ((a & 0xFF00FF) * (256 - w) + (b & 0xFF00FF) * w) >> 8;
                        let g = ((a & 0x00FF00) * (256 - w) + (b & 0x00FF00) * w) >> 8;
                        (rb & 0xFF00FF) | (g & 0x00FF00)
                    };
                    let top = lerp(canvas.px[y0 * canvas.w + x0], canvas.px[y0 * canvas.w + x1], wx);
                    let bot = lerp(canvas.px[y1 * canvas.w + x0], canvas.px[y1 * canvas.w + x1], wx);
                    lerp(top, bot, wy)
                };
            }
            s.put_row(by + y, bx, &row);
        }
        // The canvas area under the box (a pixel more each side).
        let cx0 = (px + (bx.saturating_sub(dst.0)) * pw / dst.2.max(1)).saturating_sub(1);
        let cy0 = (py + (by.saturating_sub(dst.1)) * ph / dst.3.max(1)).saturating_sub(1);
        let cw = bw * pw / dst.2.max(1) + 3;
        let ch = bh * ph / dst.3.max(1) + 3;
        return Some((k, (cx0, cy0, cw, ch)));
    }
    None
}

/// Draw the pointer on screen `k` where it shows the desktop point (x, y), or take it off that
/// screen if it doesn't.
fn place_pointer(cursor: &mut Cursor, s: &Screen, lay: &Layout, k: usize, x: i32, y: i32, full: (usize, usize, usize, usize)) {
    match lay.pointer_on(k, x, y, lay.dst(k, s, full)) {
        Some((sx, sy)) => cursor.show_at(s, sx, sy),
        None => cursor.away(s),
    }
}

/// Where the desktop goes on the screen.
struct View {
    /// The resolution it's shown at.
    res: (usize, usize),
    /// Where on the screen (x, y, w, h): all of it, or a scaled-up part with black bars.
    dst: (usize, usize, usize, usize),
}

impl View {
    /// The desktop's size in its own (text-size scaled) pixels.
    fn logical(&self, scale: u32) -> (usize, usize) {
        (layout_len(self.res.0, scale), layout_len(self.res.1, scale))
    }
}

/// Show the desktop at resolution `want` ((0, 0) = the mode the screen started in, `boot`):
/// switch the graphics card if Theos can, else scale it up from the start-up mode.
fn apply_view(screen: &mut Screen, boot: (usize, usize), want: (u32, u32)) -> View {
    let target = if want == (0, 0) { boot } else { (want.0 as usize, want.1 as usize) };
    if display::vbe_present() && (screen.width, screen.height) != target {
        match display::vbe_switch(target.0 as u32, target.1 as u32) {
            Some((base, pitch)) => {
                screen.set_mode(base, target.0, target.1, pitch);
                screen.register_for_crashes();
                kprintln!("display: switched to {}x{}", target.0, target.1);
            }
            None => kprintln!("display: couldn't switch to {}x{}", target.0, target.1),
        }
    }
    let (fw, fh) = (screen.width, screen.height);
    let res = if target.0 <= fw && target.1 <= fh && display::usable((target.0 as u32, target.1 as u32)) { target } else { (fw, fh) };
    display::set_current((res.0 as u32, res.1 as u32));
    if res == (fw, fh) {
        return View { res, dst: (0, 0, fw, fh) };
    }
    // As big as fits with the same shape, in the middle; black around it.
    let (dw, dh) = if fw * res.1 <= fh * res.0 { (fw, res.1 * fw / res.0) } else { (res.0 * fh / res.1, fh) };
    screen.clear();
    View { res, dst: ((fw - dw) / 2, (fh - dh) / 2, dw, dh) }
}

/// A full-screen message (shutting down, restarting...) on a screen whose desktop pixels
/// measure `size`.
fn message(screen: &Screen, size: (usize, usize), scale: u32, dst: (usize, usize, usize, usize), title: &str, line: &str) {
    // (Laid out in layout pixels, drawn at the screen's own when the desktop is.)
    let mut c = if native(scale) { Canvas::with_scale(dst.2, dst.3, scale) } else { Canvas::new(size.0, size.1) };
    let (w, h) = (size.0 as i32, size.1 as i32);
    c.fill_rect(0, 0, w, h, gfx::rgb(14, 20, 28));
    c.text_centered(w / 2, h / 2 - 30, title, gfx::Size::Large, true, gfx::rgb(240, 242, 245));
    c.text_centered(w / 2, h / 2 + 20, line, gfx::Size::Small, false, gfx::rgb(170, 180, 190));
    screen.present(&c, if native(scale) { 2 } else { scale }, dst);
}

fn halt() -> ! {
    loop {
        cpu_irq::disable();
        hlt();
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    // Inside work that's drawn a line round (an app's turn, the firmware's battery code on a
    // worker core): back to the line, and only that work is lost (`guard`).
    guard::catch(info);
    kprintln!("KERNEL PANIC: {}", info);
    crash::show(info);
    halt()
}
