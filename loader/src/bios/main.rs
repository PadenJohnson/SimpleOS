//! Theos's boot loader for PCs that start the old way (BIOS, or UEFI's compatibility mode): the
//! second stage, after the MBR's first. It does what the UEFI loader does, with the BIOS's
//! services instead of UEFI's: the disk through INT 13h, memory through INT 15h E820, the
//! screen through VESA BIOS Extensions (INT 10h, and EDID). Then the same handover: the
//! kernel's parts where its addresses say, its requests answered, page tables, long mode.
//!
//! It runs in 32-bit protected mode, going back to real mode for each BIOS call (entry.s).
//! Low memory: the stack under 0x7C00, this program from 0x8000 (below 0x60000), BIOS
//! buffers at 0x60000, disk reads through 0x70000.
//!
//! MIT licence, like the UEFI loader.

#![no_std]
#![no_main]

extern crate alloc;

#[path = "../conf.rs"]
mod conf;
#[path = "../elf.rs"]
mod elf;
mod fat;
#[allow(dead_code)]
#[path = "../proto.rs"]
mod proto;
#[allow(dead_code)]
#[path = "../x86.rs"]
mod x86;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};

use proto::*;
use x86::Kind;

core::arch::global_asm!(include_str!("entry.s"));

// ---- memory for the loader's own lists -------------------------------------------------------

const HEAP_SIZE: usize = 192 * 1024;
static mut HEAP: [u8; HEAP_SIZE] = [0; HEAP_SIZE];
static mut HEAP_USED: usize = 0;

struct Bump;

unsafe impl GlobalAlloc for Bump {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let base = (&raw mut HEAP) as *mut u8 as usize;
        let at = (base + HEAP_USED + l.align() - 1) & !(l.align() - 1);
        if at + l.size() > base + HEAP_SIZE {
            return core::ptr::null_mut();
        }
        HEAP_USED = at + l.size() - base;
        at as *mut u8
    }
    unsafe fn dealloc(&self, _: *mut u8, _: Layout) {}
}

#[global_allocator]
static ALLOC: Bump = Bump;

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    fail(&format!("{}", info.message()))
}

// ---- BIOS calls ----------------------------------------------------------------------------------

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Regs {
    eax: u32,
    ebx: u32,
    ecx: u32,
    edx: u32,
    esi: u32,
    edi: u32,
    ebp: u32,
    eflags: u32,
    ds: u16,
    es: u16,
}

extern "C" {
    fn theos_bios_call(int: u32, regs: *mut Regs);
}

fn bios(int: u8, r: &mut Regs) {
    unsafe { theos_bios_call(int as u32, r) }
}

impl Regs {
    fn carry(&self) -> bool {
        self.eflags & 1 != 0
    }
}

/// Buffers the BIOS fills (below 1 MiB, segment 0x6000) and where disk reads land.
const LOW: u32 = 0x60000;
const VBE_INFO: u32 = 0x0000;
const MODE_INFO: u32 = 0x0200;
const EDID: u32 = 0x0400;
const E820: u32 = 0x0500;
const DAP: u32 = 0x0600;
const BOUNCE: u32 = 0x70000;

fn low<T>(off: u32) -> *mut T {
    (LOW + off) as *mut T
}

fn print(s: &str) {
    for b in s.bytes() {
        if b == b'\n' {
            print_byte(b'\r');
        }
        print_byte(b);
    }
}

fn print_byte(b: u8) {
    let mut r = Regs { eax: 0x0e00 | b as u32, ebx: 7, ..Default::default() };
    bios(0x10, &mut r);
}

fn fail(what: &str) -> ! {
    print("\nTheos couldn't start: ");
    print(what);
    print("\n");
    loop {
        unsafe { core::arch::asm!("cli", "hlt") };
    }
}

// ---- the disk ------------------------------------------------------------------------------------

struct Disk {
    drive: u8,
}

impl Disk {
    fn new(drive: u8) -> Option<Disk> {
        let mut r = Regs { eax: 0x4100, ebx: 0x55aa, edx: drive as u32, ..Default::default() };
        bios(0x13, &mut r);
        (!r.carry() && r.ebx & 0xffff == 0xaa55).then_some(Disk { drive })
    }
}

impl fat::Disk for Disk {
    fn read(&mut self, mut lba: u64, mut count: u32, mut dst: *mut u8) -> bool {
        while count > 0 {
            let n = count.min(64);
            let mut ok = false;
            for _ in 0..3 {
                unsafe {
                    let d = low::<u8>(DAP);
                    core::ptr::write_bytes(d, 0, 16);
                    *d = 0x10;
                    (d.add(2) as *mut u16).write_unaligned(n as u16);
                    (d.add(4) as *mut u16).write_unaligned(0);
                    (d.add(6) as *mut u16).write_unaligned((BOUNCE >> 4) as u16);
                    (d.add(8) as *mut u64).write_unaligned(lba);
                }
                let mut r = Regs { eax: 0x4200, edx: self.drive as u32, esi: DAP, ds: (LOW >> 4) as u16, ..Default::default() };
                bios(0x13, &mut r);
                if !r.carry() {
                    ok = true;
                    break;
                }
                // Reset the disk and try again.
                let mut r = Regs { eax: 0, edx: self.drive as u32, ..Default::default() };
                bios(0x13, &mut r);
            }
            if !ok {
                return false;
            }
            unsafe {
                core::ptr::copy_nonoverlapping(BOUNCE as *const u8, dst, n as usize * 512);
                dst = dst.add(n as usize * 512);
            }
            lba += n as u64;
            count -= n;
        }
        true
    }
}

// ---- memory --------------------------------------------------------------------------------------

/// The computer's memory as the BIOS describes it: (base, length, E820 type).
fn memory_map() -> Vec<(u64, u64, u32)> {
    let mut v = Vec::new();
    let mut cont = 0u32;
    for _ in 0..256 {
        unsafe { core::ptr::write_bytes(low::<u8>(E820), 0, 24) };
        // (ACPI 3 extended attributes: "valid" unless the BIOS says otherwise.)
        unsafe { (low::<u32>(E820 + 20)).write(1) };
        let mut r = Regs { eax: 0xe820, ebx: cont, ecx: 24, edx: 0x534d_4150, edi: E820, es: (LOW >> 4) as u16, ..Default::default() };
        bios(0x15, &mut r);
        if r.carry() || r.eax != 0x534d_4150 {
            break;
        }
        let (base, len, ty, attr) = unsafe { (low::<u64>(E820).read_unaligned(), low::<u64>(E820 + 8).read_unaligned(), low::<u32>(E820 + 16).read(), low::<u32>(E820 + 20).read()) };
        if len > 0 && (r.ecx < 24 || attr & 1 != 0) {
            v.push((base, len, ty));
        }
        cont = r.ebx;
        if cont == 0 {
            break;
        }
    }
    if v.is_empty() {
        // Before E820 (BIOSes from the 1990s): E801's two counts, and INT 12h's low memory.
        let mut r = Regs { eax: 0xe801, ..Default::default() };
        bios(0x15, &mut r);
        if !r.carry() {
            let (k, b) = if r.eax & 0xffff != 0 { (r.eax & 0xffff, r.ebx & 0xffff) } else { (r.ecx & 0xffff, r.edx & 0xffff) };
            v.push((0x10_0000, k as u64 * 1024, 1));
            v.push((0x100_0000, b as u64 * 65536, 1));
        }
        let mut r = Regs::default();
        bios(0x12, &mut r);
        v.push((0, (r.eax & 0xffff) as u64 * 1024, 1));
    }
    v
}

/// Memory taken for the kernel and the answers: from the usable memory above 1 MiB and below
/// 4 GiB (this loader's 32-bit reach), in page runs; each remembered with its type.
struct Pages {
    free: Vec<(u64, u64)>,
    taken: Vec<(u64, u64, u64)>,
}

impl Pages {
    fn new(map: &[(u64, u64, u32)]) -> Pages {
        let mut free = Vec::new();
        for &(b, l, t) in map {
            let (start, end) = (((b.max(0x10_0000)) + 0xfff) & !0xfff, ((b + l).min(1 << 32)) & !0xfff);
            if t == 1 && end > start {
                free.push((start, end));
            }
        }
        Pages { free, taken: Vec::new() }
    }

    /// `bytes` (in whole pages) aligned to `align`, for memory type `ty`.
    fn take(&mut self, bytes: u64, align: u64, ty: u64) -> Option<u64> {
        let len = (bytes + 0xfff) & !0xfff;
        for r in self.free.iter_mut() {
            let at = (r.0 + align - 1) & !(align - 1);
            if at + len <= r.1 {
                // (What's skipped for alignment stays free: taken from the run's start.)
                if at > r.0 {
                    let before = (r.0, at);
                    r.0 = at + len;
                    self.free.push(before);
                } else {
                    r.0 = at + len;
                }
                self.taken.push((at, len, ty));
                return Some(at);
            }
        }
        None
    }
}

// ---- the screen ----------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Mode {
    number: u16,
    width: u32,
    height: u32,
    pitch: u32,
    base: u32,
    /// (size, shift) of red, green and blue.
    colours: [(u8, u8); 3],
}

/// The VESA modes with a 32-bit linear framebuffer.
fn vbe_modes() -> Vec<Mode> {
    let mut out = Vec::new();
    unsafe { core::ptr::copy_nonoverlapping(b"VBE2".as_ptr(), low::<u8>(VBE_INFO), 4) };
    let mut r = Regs { eax: 0x4f00, edi: VBE_INFO, es: (LOW >> 4) as u16, ..Default::default() };
    bios(0x10, &mut r);
    if r.eax & 0xffff != 0x004f {
        return out;
    }
    let version = unsafe { low::<u16>(VBE_INFO + 4).read_unaligned() };
    let far = unsafe { low::<u32>(VBE_INFO + 14).read_unaligned() };
    let mut at = ((far >> 16) << 4) + (far & 0xffff);
    // (The list may lie in the info block itself, which the next calls overwrite: copied first.)
    let mut numbers = Vec::new();
    for _ in 0..512 {
        let m = unsafe { (at as *const u16).read_unaligned() };
        if m == 0xffff {
            break;
        }
        numbers.push(m);
        at += 2;
    }
    for m in numbers {
        let mut r = Regs { eax: 0x4f01, ecx: m as u32, edi: MODE_INFO, es: (LOW >> 4) as u16, ..Default::default() };
        bios(0x10, &mut r);
        if r.eax & 0xffff != 0x004f {
            continue;
        }
        let i = unsafe { core::slice::from_raw_parts(low::<u8>(MODE_INFO), 256) };
        let rd16 = |o: usize| u16::from_le_bytes([i[o], i[o + 1]]) as u32;
        let attrs = rd16(0);
        // Supported, graphics, with a linear framebuffer; 32 bits a pixel, direct colour.
        if attrs & 0x91 != 0x91 || i[25] != 32 || i[27] != 6 {
            continue;
        }
        let pitch = if version >= 0x300 && rd16(50) != 0 { rd16(50) } else { rd16(16) };
        let base = u32::from_le_bytes([i[40], i[41], i[42], i[43]]);
        if base == 0 {
            continue;
        }
        out.push(Mode { number: m, width: rd16(18), height: rd16(20), pitch, base, colours: [(i[31], i[32]), (i[33], i[34]), (i[35], i[36])] });
    }
    out
}

/// The screen's description (EDID), if the BIOS can read it.
fn edid() -> Option<[u8; 128]> {
    let mut r = Regs { eax: 0x4f15, ebx: 1, edi: EDID, es: (LOW >> 4) as u16, ..Default::default() };
    bios(0x10, &mut r);
    if r.eax & 0xffff != 0x004f {
        return None;
    }
    let mut e = [0u8; 128];
    unsafe { core::ptr::copy_nonoverlapping(low::<u8>(EDID), e.as_mut_ptr(), 128) };
    (e[..8] == [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]).then_some(e)
}

/// The mode to use: the settings' resolution, else the screen's own (EDID's first detailed
/// timing), else 1024x768, else the biggest up to 1920x1200.
fn choose(modes: &[Mode], want: Option<(u32, u32)>, edid: Option<&[u8; 128]>) -> Option<Mode> {
    let find = |w: u32, h: u32| modes.iter().copied().find(|m| m.width == w && m.height == h);
    if let Some(m) = want.and_then(|(w, h)| find(w, h)) {
        return Some(m);
    }
    if let Some(e) = edid {
        let (w, h) = (e[56] as u32 | ((e[58] as u32 >> 4) << 8), e[59] as u32 | ((e[61] as u32 >> 4) << 8));
        if let Some(m) = find(w, h) {
            return Some(m);
        }
    }
    find(1024, 768).or_else(|| modes.iter().copied().filter(|m| m.width <= 1920 && m.height <= 1200).max_by_key(|m| m.width * m.height)).or_else(|| modes.first().copied())
}

// ---- firmware tables -------------------------------------------------------------------------------

fn checksum(at: u32, len: u32) -> bool {
    (0..len).fold(0u8, |s, i| s.wrapping_add(unsafe { *((at + i) as *const u8) })) == 0
}

/// The ACPI RSDP: in the first KiB of the extended BIOS data area, or the BIOS's 0xE0000-0xFFFFF.
fn find_rsdp() -> Option<u32> {
    let ebda = (unsafe { (0x40e as *const u16).read_unaligned() } as u32) << 4;
    let areas = [(ebda, ebda + 1024), (0xe0000, 0x100000)];
    for (a, b) in areas {
        if a == 0 {
            continue;
        }
        let mut p = a;
        while p + 20 <= b {
            if unsafe { *(p as *const [u8; 8]) } == *b"RSD PTR " && checksum(p, 20) {
                return Some(p);
            }
            p += 16;
        }
    }
    None
}

/// The SMBIOS entry points (32-bit "_SM_", 64-bit "_SM3_") in 0xF0000-0xFFFFF.
fn find_smbios() -> (u32, u32) {
    let (mut e32, mut e64) = (0, 0);
    let mut p = 0xf0000u32;
    while p < 0x100000 {
        let s = unsafe { *(p as *const [u8; 5]) };
        if &s[..4] == b"_SM_" && e32 == 0 && checksum(p, unsafe { *((p + 5) as *const u8) } as u32) {
            e32 = p;
        }
        if &s == b"_SM3_" && e64 == 0 && checksum(p, unsafe { *((p + 6) as *const u8) } as u32) {
            e64 = p;
        }
        p += 16;
    }
    (e32, e64)
}

// ---- the boot partition ------------------------------------------------------------------------------

/// Where the boot partition is, and what the kernel is told about the disk: (first sector,
/// partition number, MBR signature, GPT disk ID, partition ID).
struct Boot {
    lba: u64,
    index: u32,
    mbr_id: u32,
    disk_id: Uuid,
    part_id: Uuid,
}

const ESP: [u8; 16] = [0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b];
const BASIC_DATA: [u8; 16] = [0xa2, 0xa0, 0xd0, 0xeb, 0xe5, 0xb9, 0x33, 0x44, 0x87, 0xc0, 0x68, 0xb6, 0xb7, 0x26, 0x99, 0xc7];

/// The partitions that could hold Theos's boot files, the EFI system partition first.
fn partitions(disk: &mut Disk) -> Vec<Boot> {
    use fat::Disk as _;
    let mut out = Vec::new();
    let mut mbr = [0u8; 512];
    if !disk.read(0, 1, mbr.as_mut_ptr()) {
        return out;
    }
    let mbr_id = u32::from_le_bytes([mbr[440], mbr[441], mbr[442], mbr[443]]);
    let mut gpt = [0u8; 512];
    if disk.read(1, 1, gpt.as_mut_ptr()) && &gpt[..8] == b"EFI PART" {
        let first = u64::from_le_bytes(gpt[72..80].try_into().unwrap());
        let n = u32::from_le_bytes(gpt[80..84].try_into().unwrap()).min(256);
        let size = u32::from_le_bytes(gpt[84..88].try_into().unwrap()) as usize;
        let mut disk_id = Uuid::default();
        disk_id.0.copy_from_slice(&gpt[56..72]);
        let bytes = n as usize * size;
        let mut entries = alloc::vec![0u8; (bytes + 511) & !511];
        if size >= 128 && disk.read(first, ((bytes + 511) / 512) as u32, entries.as_mut_ptr()) {
            for kind in [ESP, BASIC_DATA] {
                for i in 0..n as usize {
                    let e = &entries[i * size..(i + 1) * size];
                    if e[..16] == kind {
                        let mut part_id = Uuid::default();
                        part_id.0.copy_from_slice(&e[16..32]);
                        out.push(Boot { lba: u64::from_le_bytes(e[32..40].try_into().unwrap()), index: i as u32 + 1, mbr_id, disk_id, part_id });
                    }
                }
            }
        }
        return out;
    }
    // An MBR disk: EFI (0xEF) and FAT partitions.
    for kind in [[0xef, 0xef, 0xef, 0xef], [0x0c, 0x0b, 0x0e, 0x06]] {
        for i in 0..4 {
            let e = &mbr[446 + i * 16..462 + i * 16];
            if kind.contains(&e[4]) {
                let lba = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as u64;
                out.push(Boot { lba, index: i as u32 + 1, mbr_id, disk_id: Uuid::default(), part_id: Uuid::default() });
            }
        }
    }
    out
}

// ---- the start ---------------------------------------------------------------------------------------

/// Proto's memory types for E820's.
fn kind_of(e820: u32) -> u64 {
    match e820 {
        1 => USABLE,
        3 => ACPI_RECLAIMABLE,
        4 => proto::ACPI_NVS,
        5 => BAD_MEMORY,
        _ => RESERVED,
    }
}

#[no_mangle]
pub extern "C" fn bios_main(drive: u32) -> ! {
    let drive = drive as u8;
    let mut disk = Disk::new(drive).or_else(|| Disk::new(0x80)).unwrap_or_else(|| fail("the BIOS can't read the disk by block number"));
    let map = memory_map();
    let mut pages = Pages::new(&map);

    // The boot partition: the first one with Theos's files.
    let mut found = None;
    for b in partitions(&mut disk) {
        if let Some(mut fs) = fat::Fat::mount(&mut disk, b.lba) {
            if ["/boot/theos.conf", "/boot/limine.conf", "/boot/kernel"].iter().any(|p| fs.find(&mut disk, p).is_some()) {
                found = Some((b, fs));
                break;
            }
        }
    }
    let Some((boot, mut fs)) = found else { fail("no boot partition with Theos on this disk") };

    // A file into pages of its own: (address, size).
    let load = |fs: &mut fat::Fat, disk: &mut Disk, pages: &mut Pages, path: &str| -> Option<(u64, u64)> {
        let e = fs.find(disk, path)?;
        let at = pages.take(e.size as u64 + 512, 4096, EXECUTABLE_AND_MODULES).unwrap_or_else(|| fail("not enough memory for the files"));
        fs.read(disk, e, at as *mut u8).then_some((at, e.size as u64))
    };

    // The settings.
    let text = ["/boot/theos.conf", "/boot/limine.conf"]
        .iter()
        .find_map(|p| fs.find(&mut disk, p).map(|e| (*p, e)))
        .map(|(_, e)| {
            let mut v = alloc::vec![0u8; (e.size as usize + 511) & !511];
            fs.read(&mut disk, e, v.as_mut_ptr());
            v.truncate(e.size as usize);
            String::from_utf8_lossy(&v).into_owned()
        })
        .unwrap_or_default();
    let conf = conf::parse(&text);

    // The kernel's file, and its parts where its addresses say.
    let Some((kfile, klen)) = load(&mut fs, &mut disk, &mut pages, &conf.kernel) else { fail(&format!("{} is missing", conf.kernel)) };
    let kbytes = unsafe { core::slice::from_raw_parts(kfile as *const u8, klen as usize) };
    let elf = elf::parse(kbytes).unwrap_or_else(|m| fail(m));
    let (lo, hi) = elf.span();
    let kphys = pages.take(hi - lo, 2 << 20, EXECUTABLE_AND_MODULES).unwrap_or_else(|| fail("not enough memory for the kernel"));
    unsafe { core::ptr::write_bytes(kphys as *mut u8, 0, (hi - lo) as usize) };
    for s in &elf.segments {
        let dst = kphys + (s.vaddr - lo);
        unsafe { core::ptr::copy_nonoverlapping(kbytes.as_ptr().add(s.offset as usize), dst as *mut u8, s.filesz as usize) };
    }
    let kimage = unsafe { core::slice::from_raw_parts_mut(kphys as *mut u64, ((hi - lo) / 8) as usize) };
    let mut requests = Vec::new();
    if !proto::scan(kimage, &mut requests) {
        fail("the kernel needs a newer boot protocol than this loader speaks");
    }
    let wants = |id: [u64; 2]| requests.iter().copied().find(|r| r.id == id);

    // The answers' room, and the files to load with the kernel.
    let arena_base = pages.take(256 * 4096, 4096, BOOTLOADER_RECLAIMABLE).unwrap_or_else(|| fail("not enough memory"));
    unsafe { core::ptr::write_bytes(arena_base as *mut u8, 0, 256 * 4096) };
    let mut arena = Arena { base: arena_base, used: 0, size: 256 * 4096, hhdm: x86::HHDM };
    let mut modules: Vec<(String, u64, u64)> = Vec::new();
    for m in &conf.modules {
        if let Some((at, len)) = load(&mut fs, &mut disk, &mut pages, m) {
            modules.push((m.clone(), at, len));
        }
    }

    // The screen.
    let modes = vbe_modes();
    let ed = edid();
    let Some(mode) = choose(&modes, conf.resolution, ed.as_ref()) else { fail("the graphics card offers no 32-bit VESA mode") };
    let (fb_base, fb_len) = (mode.base as u64, mode.pitch as u64 * mode.height as u64);
    if let Some(r) = wants(FRAMEBUFFER) {
        let (edid_size, edid_ptr) = match ed {
            Some(e) => {
                let p = arena.take(128);
                unsafe { core::ptr::copy_nonoverlapping(e.as_ptr(), p as *mut u8, 128) };
                (128, arena.virt(p))
            }
            None => (0, 0),
        };
        let list = arena.take(8 * modes.len() as u64);
        for (k, m) in modes.iter().enumerate() {
            let (_, v) = arena.put(VideoMode {
                pitch: m.pitch as u64,
                width: m.width as u64,
                height: m.height as u64,
                bpp: 32,
                memory_model: 1,
                red_size: m.colours[0].0,
                red_shift: m.colours[0].1,
                green_size: m.colours[1].0,
                green_shift: m.colours[1].1,
                blue_size: m.colours[2].0,
                blue_shift: m.colours[2].1,
            });
            unsafe { *((list + 8 * k as u64) as *mut u64) = v };
        }
        let (_, fbv) = arena.put(Framebuffer {
            addr: fb_base + x86::HHDM,
            width: mode.width as u64,
            height: mode.height as u64,
            pitch: mode.pitch as u64,
            bpp: 32,
            memory_model: 1,
            red_size: mode.colours[0].0,
            red_shift: mode.colours[0].1,
            green_size: mode.colours[1].0,
            green_shift: mode.colours[1].1,
            blue_size: mode.colours[2].0,
            blue_shift: mode.colours[2].1,
            unused: [0; 7],
            edid_size,
            edid: edid_ptr,
            mode_ct: modes.len() as u64,
            modes: arena.virt(list),
        });
        let (fl, _) = arena.put(fbv);
        let (_, resp) = arena.put(ListResponse { revision: 1, count: 1, list: arena.virt(fl as u64) });
        r.set_response(resp);
    }

    if let Some(r) = wants(HHDM) {
        let (_, v) = arena.put(Value { revision: 0, value: x86::HHDM });
        r.set_response(v);
    }
    let stack_size = (wants(STACK_SIZE).map(|r| r.extra(0)).unwrap_or(0).max(64 * 1024) + 4095) & !4095;
    let stack = pages.take(stack_size, 4096, BOOTLOADER_RECLAIMABLE).unwrap_or_else(|| fail("not enough memory for the stack"));
    if let Some(r) = wants(STACK_SIZE) {
        let (_, v) = arena.put(0u64);
        r.set_response(v);
    }
    let cmdline_v = arena.string(&conf.cmdline);
    if let Some(r) = wants(CMDLINE) {
        let (_, v) = arena.put(Value { revision: 0, value: cmdline_v });
        r.set_response(v);
    }
    if let (Some(r), Some(rsdp)) = (wants(RSDP), find_rsdp()) {
        let (_, v) = arena.put(Value { revision: 0, value: rsdp as u64 });
        r.set_response(v);
    }
    if let Some(r) = wants(proto::SMBIOS) {
        let (s32, s64) = find_smbios();
        if s32 != 0 || s64 != 0 {
            let (_, v) = arena.put(SmbiosResponse { revision: 0, entry_32: s32 as u64, entry_64: s64 as u64 });
            r.set_response(v);
        }
    }
    let file = |arena: &mut Arena, path: &str, at: u64, len: u64, string: u64| -> u64 {
        let pv = arena.string(path);
        let (_, v) = arena.put(proto::File {
            revision: 0,
            addr: at + x86::HHDM,
            size: len,
            path: pv,
            string,
            media_type: 0,
            unused: 0,
            tftp_ip: 0,
            tftp_port: 0,
            partition_idx: boot.index,
            mbr_disk_id: boot.mbr_id,
            gpt_disk_id: boot.disk_id,
            gpt_partition_id: boot.part_id,
            partition_uuid: Uuid::default(),
        });
        v
    };
    if let Some(r) = wants(EXECUTABLE_FILE) {
        let f = file(&mut arena, &conf.kernel, kfile, klen, cmdline_v);
        let (_, v) = arena.put(FileResponse { revision: 0, file: f });
        r.set_response(v);
    }
    if let Some(r) = wants(MODULE) {
        let list = arena.take(8 * modules.len().max(1) as u64);
        let empty = arena.string("");
        for (k, (path, at, len)) in modules.iter().enumerate() {
            let f = file(&mut arena, path, *at, *len, empty);
            unsafe { *((list + 8 * k as u64) as *mut u64) = f };
        }
        let (_, v) = arena.put(ListResponse { revision: 0, count: modules.len() as u64, list: arena.virt(list) });
        r.set_response(v);
    }

    // Page tables: the first 4 GiB and all memory above at the HHDM (the framebuffer
    // write-combined), the kernel where it's linked, the jump one to one.
    let table_pages = 512u64;
    let pool = pages.take(table_pages * 4096, 4096, BOOTLOADER_RECLAIMABLE).unwrap_or_else(|| fail("not enough memory for page tables"));
    let mut t = x86::Tables::new(pool, table_pages);
    let top = map.iter().filter(|e| e.2 == 1 || e.2 == 3 || e.2 == 4).map(|e| e.0 + e.1).max().unwrap_or(0).max(1 << 32);
    let fb0 = fb_base & !0xfff;
    let fb1 = (fb_base + fb_len + 0xfff) & !0xfff;
    for (b, l) in [(0, fb0), (fb1, top.saturating_sub(fb1))] {
        if l > 0 {
            t.map(x86::HHDM + b, b, (l + 0xfff) & !0xfff, Kind::Data);
        }
    }
    t.map(x86::HHDM + fb0, fb0, fb1 - fb0, Kind::Framebuffer);
    for s in &elf.segments {
        let kind = if s.flags & 1 != 0 { Kind::Code } else if s.flags & 2 != 0 { Kind::Data } else { Kind::ReadOnly };
        let start = s.vaddr & !0xfff;
        let end = (s.vaddr + s.memsz + 0xfff) & !0xfff;
        t.map(start, kphys + (start - lo), end - start, kind);
    }
    let (c0, c1) = x86::enter_code();
    let c0 = c0 & !0xfff;
    t.map(c0, c0, (c1 - c0 + 0xfff) & !0xfff, Kind::Code);

    // The memory map: E820's, with what's taken here and the framebuffer as their own.
    if let Some(r) = wants(MEMORY_MAP) {
        let mut cuts: Vec<(u64, u64, u64)> = pages.taken.clone();
        cuts.push((fb0, fb1 - fb0, FRAMEBUFFER_MEMORY));
        // (The first page: the real-mode interrupt table and the BIOS's data.)
        cuts.push((0, 0x1000, RESERVED));
        cuts.sort_by_key(|c| c.0);
        let mut list: Vec<MemoryMapEntry> = Vec::new();
        for &(b, l, t820) in &map {
            let mut at = b;
            let end = b + l;
            for &(cb, cl, _) in &cuts {
                let ce = cb + cl;
                if ce <= at || cb >= end {
                    continue;
                }
                if cb > at {
                    list.push(MemoryMapEntry { base: at, length: cb - at, ty: kind_of(t820) });
                }
                at = ce.min(end);
            }
            if end > at {
                list.push(MemoryMapEntry { base: at, length: end - at, ty: kind_of(t820) });
            }
        }
        for &(cb, cl, ct) in &cuts {
            list.push(MemoryMapEntry { base: cb, length: cl, ty: ct });
        }
        list.sort_by_key(|e| e.base);
        let mut joined: Vec<MemoryMapEntry> = Vec::new();
        for e in list {
            match joined.last_mut() {
                Some(p) if p.ty == e.ty && p.base + p.length == e.base => p.length += e.length,
                _ => joined.push(e),
            }
        }
        let entries = arena.take(core::mem::size_of::<MemoryMapEntry>() as u64 * joined.len() as u64);
        let ptrs = arena.take(8 * joined.len() as u64);
        for (i, e) in joined.iter().enumerate() {
            let p = entries + (i * core::mem::size_of::<MemoryMapEntry>()) as u64;
            unsafe {
                (p as *mut MemoryMapEntry).write(*e);
                *((ptrs + 8 * i as u64) as *mut u64) = arena.virt(p);
            }
        }
        let (_, v) = arena.put(MemoryMapResponse { revision: 0, entry_ct: joined.len() as u64, entries: arena.virt(ptrs) });
        r.set_response(v);
    }
    let gdtr = x86::prepare(&mut arena);

    // The screen mode, last: after it, nothing more can be shown in text.
    let mut r = Regs { eax: 0x4f02, ebx: mode.number as u32 | 0x4000, ..Default::default() };
    bios(0x10, &mut r);
    if r.eax & 0xffff != 0x004f {
        fail("the graphics card wouldn't switch to its graphics mode");
    }
    x86::enter(&t, x86::HHDM + stack + stack_size, elf.entry, gdtr)
}
