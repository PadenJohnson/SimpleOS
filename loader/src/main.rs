//! Theos's boot loader: a UEFI program that loads the Theos kernel and starts it, in place
//! of Limine. It speaks the boot protocol the kernel already knows (Limine's, base revision
//! 3), so the kernel starts the same whichever loader brought it.
//!
//! What it does, in order: read the settings (`boot/theos.conf`, or `boot/limine.conf` on an
//! older stick), the kernel and the files to load with it from the volume it was started
//! from; choose the screen mode; place the kernel's parts where its addresses say, in memory
//! of their own; answer the kernel's requests (framebuffer, memory map, ACPI and SMBIOS
//! tables, the command line, its own file and the disk it came from, the date); build page
//! tables; leave the firmware's boot services; and jump.
//!
//! Licensed under the MIT licence (`LICENSE` beside this folder), unlike the rest of Theos,
//! so that a signed copy of it could be offered to Microsoft one day.

#![no_std]
#![no_main]

extern crate alloc;

mod conf;
mod ed25519;
mod elf;
mod proto;
mod sha512;
mod signed;
#[allow(dead_code)]
mod uefi;
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
mod x86;
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
use x86 as arch;
#[cfg(target_arch = "aarch64")]
mod arm;
#[cfg(target_arch = "aarch64")]
use arm as arch;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;

use arch::Kind;
use proto::*;
use uefi::*;

static mut EFI: Option<Efi> = None;

fn efi() -> &'static Efi {
    unsafe { (*core::ptr::addr_of!(EFI)).as_ref().unwrap() }
}

// ---- memory from the firmware (until the loader leaves it) ----------------------------------

struct Pool;

unsafe impl core::alloc::GlobalAlloc for Pool {
    unsafe fn alloc(&self, l: core::alloc::Layout) -> *mut u8 {
        // (UEFI's pool is 8-aligned; more is asked for rarely, and then a little extra.)
        let extra = if l.align() > 8 { l.align() } else { 0 };
        let mut p: *mut u8 = core::ptr::null_mut();
        if (efi().bs().allocate_pool)(LOADER_DATA, l.size() + extra, &mut p) != SUCCESS {
            return core::ptr::null_mut();
        }
        if extra > 0 {
            p = ((p as usize + l.align() - 1) & !(l.align() - 1)) as *mut u8;
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: core::alloc::Layout) {
        if l.align() <= 8 {
            (efi().bs().free_pool)(p);
        }
    }
}

#[global_allocator]
static POOL: Pool = Pool;

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // (Before the firmware is left, say why; after, there's no one to tell.)
    unsafe {
        if let Some(e) = (*core::ptr::addr_of!(EFI)).as_ref() {
            e.print(&format!("\nTheos couldn't start: {}\n", info.message()));
        }
    }
    loop {
        core::hint::spin_loop();
    }
}

fn fail(what: &str) -> ! {
    efi().print(&format!("\nTheos couldn't start: {}\n", what));
    loop {
        (efi().bs().stall)(1_000_000);
    }
}

// ---- the kernel's signature -------------------------------------------------------------

/// The public key this loader trusts: after the mark, written in by `mkimg sign-loader`
/// (zeros until then).
#[used]
static TRUSTED: [u8; 64] = {
    let mut k = [0u8; 64];
    let mut i = 0;
    while i < 32 {
        k[i] = signed::KEY_MARK[i];
        i += 1;
    }
    k
};

fn check_signature(kernel: &[u8]) {
    // (Read as memory: the compiler would otherwise take the zeros above as the key.)
    let mut key = [0u8; 32];
    for (i, k) in key.iter_mut().enumerate() {
        *k = unsafe { core::ptr::read_volatile(&TRUSTED[32 + i]) };
    }
    let why = match signed::split(kernel) {
        _ if key == [0; 32] => "this boot loader has no key to check Theos with",
        (_, None) => "this Theos kernel isn't signed",
        (_, Some(s)) if s.key != key => "this Theos kernel was signed by someone else than the maker of this boot loader",
        (data, Some(s)) if !ed25519::verify(&key, &[data], &s.sig) => "this Theos kernel's signature doesn't match it (the file was changed or damaged)",
        _ => return,
    };
    fail(&format!(
        "Secure Boot is on, and {}.\n\nPut the stick's boot folder back as it came (or use a new Theos stick), or turn\nSecure Boot off in the computer's setup.",
        why
    ));
}

// ---- files ------------------------------------------------------------------------------

fn utf16(path: &str) -> Vec<u16> {
    path.chars().map(|c| if c == '/' { '\\' as u16 } else { c as u16 }).chain(core::iter::once(0)).collect()
}

/// A file from the boot volume, in pages of memory type `ty`: (address, size).
fn read_file(root: *mut uefi::File, path: &str, ty: u32) -> Option<(u64, u64)> {
    let name = utf16(path.trim_start_matches('/'));
    let mut f: *mut uefi::File = core::ptr::null_mut();
    unsafe {
        if ((*root).open)(root, &mut f, name.as_ptr(), 1, 0) != SUCCESS {
            return None;
        }
        let mut info = [0u64; 64];
        let mut size = core::mem::size_of_val(&info);
        if ((*f).get_info)(f, &FILE_INFO, &mut size, info.as_mut_ptr() as *mut c_void) != SUCCESS {
            ((*f).close)(f);
            return None;
        }
        let len = info[1];
        let at = efi().pages(((len + 4095) / 4096).max(1) as usize, ty)?;
        let mut got = len as usize;
        let ok = ((*f).read)(f, &mut got, at as *mut c_void) == SUCCESS && got as u64 == len;
        ((*f).close)(f);
        ok.then_some((at, len))
    }
}

/// The boot disk's GPT ID and the partition the loader came from (its number, its GPT ID or
/// the MBR disk signature), found from the volume's device path.
fn boot_disk(device: Handle) -> (Uuid, Uuid, u32, u32) {
    let (mut disk, mut part, mut idx, mut mbr) = (Uuid::default(), Uuid::default(), 0u32, 0u32);
    let Some(dp) = efi().protocol::<DevicePath>(device, &DEVICE_PATH) else { return (disk, part, idx, mbr) };
    // Our path's nodes up to the partition (HardDrive node: type 4, subtype 1).
    let mut nodes = Vec::new();
    let mut p = dp as *const u8;
    unsafe {
        loop {
            let (ty, sub, len) = (*p, *p.add(1), u16::from_le_bytes([*p.add(2), *p.add(3)]) as usize);
            if ty == 0x7f || len < 4 {
                break;
            }
            if ty == 4 && sub == 1 && len >= 42 {
                idx = u32::from_le_bytes(core::slice::from_raw_parts(p.add(4), 4).try_into().unwrap());
                let sig = core::slice::from_raw_parts(p.add(24), 16);
                match (*p.add(40), *p.add(41)) {
                    (2, 2) => part.0.copy_from_slice(sig),
                    (1, 1) => mbr = u32::from_le_bytes(sig[0..4].try_into().unwrap()),
                    _ => {}
                }
                break;
            }
            nodes.extend_from_slice(core::slice::from_raw_parts(p, len));
            p = p.add(len);
        }
    }
    // The whole disk: the BlockIO device whose path is ours up to the partition. Its GPT
    // header (block 1) has the disk's ID at byte 56.
    let mut count = 0usize;
    let mut handles: *mut Handle = core::ptr::null_mut();
    if (efi().bs().locate_handle_buffer)(2, &BLOCK_IO, core::ptr::null_mut(), &mut count, &mut handles) != SUCCESS {
        return (disk, part, idx, mbr);
    }
    for i in 0..count {
        let h = unsafe { *handles.add(i) };
        let (Some(bio), Some(hp)) = (efi().protocol::<BlockIo>(h, &BLOCK_IO), efi().protocol::<DevicePath>(h, &DEVICE_PATH)) else { continue };
        let media = unsafe { &*(*bio).media };
        if media.logical_partition != 0 || media.media_present == 0 {
            continue;
        }
        // Its path (without the end node) must be exactly our path up to the partition.
        let mut q = hp as *const u8;
        let mut mine = Vec::new();
        unsafe {
            loop {
                let (ty, len) = (*q, u16::from_le_bytes([*q.add(2), *q.add(3)]) as usize);
                if ty == 0x7f || len < 4 {
                    break;
                }
                mine.extend_from_slice(core::slice::from_raw_parts(q, len));
                q = q.add(len);
            }
        }
        if mine != nodes {
            continue;
        }
        let bs = media.block_size.max(512) as usize;
        let mut buf = alloc::vec![0u8; bs];
        if unsafe { ((*bio).read_blocks)(bio, media.media_id, 1, bs, buf.as_mut_ptr() as *mut c_void) } == SUCCESS && &buf[0..8] == b"EFI PART" {
            disk.0.copy_from_slice(&buf[56..72]);
        }
        break;
    }
    (disk, part, idx, mbr)
}

/// UEFI's time as seconds since 1970 (taken as UTC, as the protocol's date at boot is).
fn unix_time(t: &Time) -> i64 {
    let (y, m, d) = (t.year as i64, t.month as i64, t.day as i64);
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days * 86400 + t.hour as i64 * 3600 + t.minute as i64 * 60 + t.second as i64
}

// ---- the screen -------------------------------------------------------------------------

fn mask_bits(m: u32) -> (u8, u8) {
    if m == 0 {
        return (0, 0);
    }
    (m.count_ones() as u8, m.trailing_zeros() as u8)
}

/// A mode's colours as the protocol describes them (only 32-bit ones are offered).
fn colours(info: &ModeInfo) -> Option<[(u8, u8); 3]> {
    match info.pixel_format {
        0 => Some([(8, 0), (8, 8), (8, 16)]),
        1 => Some([(8, 16), (8, 8), (8, 0)]),
        2 => {
            let all = info.red_mask | info.green_mask | info.blue_mask | info.reserved_mask;
            (all.count_ones() <= 32 && (32 - all.leading_zeros()) > 24).then(|| [mask_bits(info.red_mask), mask_bits(info.green_mask), mask_bits(info.blue_mask)])
        }
        _ => None,
    }
}

struct Screen {
    gop: *mut GraphicsOutput,
    handle: Handle,
}

fn screen() -> Option<Screen> {
    let mut count = 0usize;
    let mut handles: *mut Handle = core::ptr::null_mut();
    if (efi().bs().locate_handle_buffer)(2, &GRAPHICS_OUTPUT, core::ptr::null_mut(), &mut count, &mut handles) != SUCCESS || count == 0 {
        return None;
    }
    // (The console's own screen when there are several.)
    let con = unsafe { (*efi().st).console_out_handle };
    let pick = (0..count).map(|i| unsafe { *handles.add(i) }).find(|&h| h == con).unwrap_or(unsafe { *handles });
    efi().protocol::<GraphicsOutput>(pick, &GRAPHICS_OUTPUT).map(|gop| Screen { gop, handle: pick })
}

// ---- start ------------------------------------------------------------------------------

#[no_mangle]
pub extern "efiapi" fn efi_main(image: Handle, st: *mut SystemTable) -> Status {
    unsafe { EFI = Some(Efi { image, st }) };
    let e = efi();
    // (No five-minute watchdog: Theos takes the computer.)
    (e.bs().set_watchdog_timer)(0, 0, 0, core::ptr::null());

    let Some(li) = e.protocol::<LoadedImage>(image, &LOADED_IMAGE) else { fail("no loaded-image protocol") };
    let device = unsafe { (*li).device_handle };
    let Some(fs) = e.protocol::<SimpleFileSystem>(device, &SIMPLE_FILE_SYSTEM) else { fail("the boot volume can't be read") };
    let mut root: *mut uefi::File = core::ptr::null_mut();
    if unsafe { ((*fs).open_volume)(fs, &mut root) } != SUCCESS {
        fail("the boot volume can't be opened");
    }

    // The settings.
    let text = ["/boot/theos.conf", "/boot/limine.conf"]
        .iter()
        .find_map(|p| read_file(root, p, LOADER_DATA))
        .map(|(at, len)| String::from_utf8_lossy(unsafe { core::slice::from_raw_parts(at as *const u8, len as usize) }).into_owned())
        .unwrap_or_default();
    let conf = conf::parse(&text);

    // The kernel's file (kept: the kernel is told where it is).
    let Some((kfile, klen)) = read_file(root, &conf.kernel, THEOS_KERNEL) else { fail(&format!("{} is missing", conf.kernel)) };
    let kbytes = unsafe { core::slice::from_raw_parts(kfile as *const u8, klen as usize) };
    // With Secure Boot on, only a kernel signed with the key this loader carries.
    if e.secure_boot() {
        check_signature(kbytes);
    }
    let elf = elf::parse(kbytes).unwrap_or_else(|m| fail(m));

    // Its parts where its addresses say: one run of memory for all of them.
    let (lo, hi) = elf.span();
    let kphys = e.pages(((hi - lo) / 4096) as usize, THEOS_KERNEL).unwrap_or_else(|| fail("no memory for the kernel"));
    for s in &elf.segments {
        let dst = kphys + (s.vaddr - lo);
        unsafe { core::ptr::copy_nonoverlapping(kbytes.as_ptr().add(s.offset as usize), dst as *mut u8, s.filesz as usize) };
    }
    arch::after_copy(kphys, hi - lo);

    // Its requests.
    let kimage = unsafe { core::slice::from_raw_parts_mut(kphys as *mut u64, ((hi - lo) / 8) as usize) };
    let mut requests = Vec::new();
    if !proto::scan(kimage, &mut requests) {
        fail("the kernel needs a newer boot protocol than this loader speaks");
    }
    let wants = |id: [u64; 2]| requests.iter().copied().find(|r| r.id == id);

    // Room for the answers, and the files to load with the kernel.
    let mut arena = Arena { base: e.pages(256, THEOS_RECLAIMABLE).unwrap_or_else(|| fail("no memory")), used: 0, size: 256 * 4096, hhdm: arch::HHDM };
    let mut modules: Vec<(String, u64, u64)> = Vec::new();
    for m in &conf.modules {
        match read_file(root, m, THEOS_KERNEL) {
            Some((at, len)) => modules.push((m.clone(), at, len)),
            None => e.print(&format!("Theos: {} is missing\n", m)),
        }
    }

    // The screen: the mode the settings ask for, else the one it's in.
    let scr = screen().unwrap_or_else(|| fail("no screen (UEFI graphics output)"));
    let gop = scr.gop;
    let mut modes: Vec<(u32, ModeInfo)> = Vec::new();
    unsafe {
        for n in 0..(*(*gop).mode).max_mode {
            let mut size = 0usize;
            let mut info: *mut ModeInfo = core::ptr::null_mut();
            if ((*gop).query_mode)(gop, n, &mut size, &mut info) == SUCCESS && colours(&*info).is_some() {
                modes.push((n, *info));
            }
        }
        if let Some((w, h)) = conf.resolution {
            if let Some(&(n, _)) = modes.iter().find(|(_, i)| i.horizontal_resolution == w && i.vertical_resolution == h) {
                if n != (*(*gop).mode).mode {
                    ((*gop).set_mode)(gop, n);
                }
            }
        }
    }
    let (fb_base, fb_size, info) = unsafe { ((*(*gop).mode).frame_buffer_base, (*(*gop).mode).frame_buffer_size as u64, *(*(*gop).mode).info) };
    let Some(col) = colours(&info) else { fail("the screen has no 32-bit framebuffer") };
    let pitch = info.pixels_per_scan_line as u64 * 4;
    let fb_len = (pitch * info.vertical_resolution as u64).max(fb_size);

    if let Some(r) = wants(FRAMEBUFFER) {
        let edid = e.protocol::<Edid>(scr.handle, &EDID_ACTIVE).or_else(|| e.protocol::<Edid>(scr.handle, &EDID_DISCOVERED));
        let (edid_size, edid_ptr) = match edid {
            Some(ed) if unsafe { (*ed).size > 0 && !(*ed).edid.is_null() } => {
                let n = unsafe { (*ed).size } as u64;
                let p = arena.take(n);
                unsafe { core::ptr::copy_nonoverlapping((*ed).edid, p as *mut u8, n as usize) };
                (n, arena.virt(p))
            }
            _ => (0, 0),
        };
        let list = arena.take(8 * modes.len() as u64);
        for (k, (_, m)) in modes.iter().enumerate() {
            let c = colours(m).unwrap();
            let (_, v) = arena.put(VideoMode {
                pitch: m.pixels_per_scan_line as u64 * 4,
                width: m.horizontal_resolution as u64,
                height: m.vertical_resolution as u64,
                bpp: 32,
                memory_model: 1,
                red_size: c[0].0,
                red_shift: c[0].1,
                green_size: c[1].0,
                green_shift: c[1].1,
                blue_size: c[2].0,
                blue_shift: c[2].1,
            });
            unsafe { *((list + 8 * k as u64) as *mut u64) = v };
        }
        let (_, fbv) = arena.put(Framebuffer {
            addr: fb_base + arch::HHDM,
            width: info.horizontal_resolution as u64,
            height: info.vertical_resolution as u64,
            pitch,
            bpp: 32,
            memory_model: 1,
            red_size: col[0].0,
            red_shift: col[0].1,
            green_size: col[1].0,
            green_shift: col[1].1,
            blue_size: col[2].0,
            blue_shift: col[2].1,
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
        let (_, v) = arena.put(Value { revision: 0, value: arch::HHDM });
        r.set_response(v);
    }
    // The kernel's stack (as big as it asks, at least 64 KiB).
    let stack_size = wants(STACK_SIZE).map(|r| r.extra(0)).unwrap_or(0).max(64 * 1024);
    let stack = e.pages(((stack_size + 4095) / 4096) as usize, THEOS_RECLAIMABLE).unwrap_or_else(|| fail("no memory for the stack"));
    if let Some(r) = wants(STACK_SIZE) {
        let (_, v) = arena.put(0u64);
        r.set_response(v);
    }
    let cmdline_v = arena.string(&conf.cmdline);
    if let Some(r) = wants(CMDLINE) {
        let (_, v) = arena.put(Value { revision: 0, value: cmdline_v });
        r.set_response(v);
    }
    if let Some(r) = wants(RSDP) {
        if let Some(a) = e.config_table(&ACPI_20).or_else(|| e.config_table(&ACPI_10)) {
            let (_, v) = arena.put(Value { revision: 0, value: a });
            r.set_response(v);
        }
    }
    if let Some(r) = wants(proto::SMBIOS) {
        let (s32, s64) = (e.config_table(&uefi::SMBIOS).unwrap_or(0), e.config_table(&SMBIOS3).unwrap_or(0));
        if s32 != 0 || s64 != 0 {
            let (_, v) = arena.put(SmbiosResponse { revision: 0, entry_32: s32, entry_64: s64 });
            r.set_response(v);
        }
    }
    if let Some(r) = wants(DATE_AT_BOOT) {
        let mut t = Time::default();
        if (e.rt().get_time)(&mut t, core::ptr::null_mut()) == SUCCESS {
            let (_, v) = arena.put(Value { revision: 0, value: unix_time(&t) as u64 });
            r.set_response(v);
        }
    }
    let (disk, part, idx, mbr) = boot_disk(device);
    let file = |arena: &mut Arena, path: &str, at: u64, len: u64, string: u64| -> u64 {
        let pv = arena.string(path);
        let (_, v) = arena.put(proto::File {
            revision: 0,
            addr: at + arch::HHDM,
            size: len,
            path: pv,
            string,
            media_type: 0,
            unused: 0,
            tftp_ip: 0,
            tftp_port: 0,
            partition_idx: idx,
            mbr_disk_id: mbr,
            gpt_disk_id: disk,
            gpt_partition_id: part,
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
    // The other cores (on ARM: each with a stack as big as the first one's).
    let rsdp = e.config_table(&ACPI_20);
    arch::other_cores(&mut arena, wants(MP), stack_size, rsdp, &mut |n| e.pages(n, THEOS_RECLAIMABLE));

    // The memory map, as far as it's known now: for the page tables (all of memory at the
    // HHDM). The final one is read again after leaving the firmware.
    let mut map = MemoryMap::new();
    map.read();
    let tables_pages = 512;
    let pool = e.pages(tables_pages, THEOS_RECLAIMABLE).unwrap_or_else(|| fail("no memory for page tables"));
    let mut t = arch::Tables::new(pool, tables_pages as u64);
    for (base, len, ty) in map.ranges() {
        if mapped_at_hhdm(ty) {
            // (The framebuffer's part is mapped with its own memory type below.)
            for (b, l) in minus(base, len, fb_base, fb_len) {
                t.map(arch::HHDM + b, b, l, Kind::Data);
            }
        }
    }
    let fb_start = fb_base & !0xfff;
    t.map(arch::HHDM + fb_start, fb_start, (fb_base + fb_len - fb_start + 0xfff) & !0xfff, Kind::Framebuffer);
    for s in &elf.segments {
        let kind = if s.flags & 1 != 0 { Kind::Code } else if s.flags & 2 != 0 { Kind::Data } else { Kind::ReadOnly };
        let start = s.vaddr & !0xfff;
        let end = (s.vaddr + s.memsz + 0xfff) & !0xfff;
        t.map(start, kphys + (start - lo), end - start, kind);
    }
    // The jump into the kernel, one to one, so it goes on after the switch.
    let (c0, c1) = arch::enter_code();
    let c0 = c0 & !0xfff;
    t.map(c0, c0, (c1 - c0 + 0xfff) & !0xfff, Kind::Code);

    let memmap_resp = wants(MEMORY_MAP).map(|r| {
        let entries = arena.take(core::mem::size_of::<MemoryMapEntry>() as u64 * MAX_ENTRIES as u64);
        let ptrs = arena.take(8 * MAX_ENTRIES as u64);
        let (resp, v) = arena.put(MemoryMapResponse { revision: 0, entry_ct: 0, entries: arena.virt(ptrs) });
        r.set_response(v);
        (resp, entries, ptrs)
    });
    let gdtr = arch::prepare(&mut arena);
    let entry = elf.entry;
    let stack_top = arch::HHDM + stack + ((stack_size + 4095) & !4095);

    // Leave the firmware (the map's key must be the latest: read it again if it changed).
    let mut left = false;
    for _ in 0..4 {
        let key = map.read();
        if (e.bs().exit_boot_services)(image, key) == SUCCESS {
            left = true;
            break;
        }
    }
    if !left {
        fail("the firmware wouldn't let go");
    }
    // From here: no firmware, no allocations. The final memory map for the kernel.
    if let Some((resp, entries, ptrs)) = memmap_resp {
        let n = map.convert(entries as *mut MemoryMapEntry, (fb_base, fb_len), arch::HHDM, ptrs as *mut u64);
        unsafe { (*resp).entry_ct = n as u64 };
    }
    arch::enter(&t, stack_top, entry, gdtr)
}

/// Memory UEFI describes that the kernel can reach through the HHDM: everything but device
/// registers and the firmware's reserved holes.
fn mapped_at_hhdm(ty: u32) -> bool {
    matches!(ty, LOADER_CODE | LOADER_DATA | BOOT_SERVICES_CODE | BOOT_SERVICES_DATA | 5 | 6 | CONVENTIONAL | ACPI_RECLAIM | uefi::ACPI_NVS | 14 | THEOS_KERNEL | THEOS_RECLAIMABLE)
}

/// [base, base+len) without [cut, cut+cut_len): up to two pieces (page-aligned).
fn minus(base: u64, len: u64, cut: u64, cut_len: u64) -> impl Iterator<Item = (u64, u64)> {
    let (end, cut_end) = (base + len, (cut + cut_len + 0xfff) & !0xfff);
    let cut = cut & !0xfff;
    let a = (base, cut.min(end).saturating_sub(base));
    let b = (cut_end.max(base), end.saturating_sub(cut_end.max(base)));
    let whole = cut_end <= base || cut >= end;
    [if whole { (base, len) } else { a }, if whole { (0, 0) } else { b }].into_iter().filter(|&(_, l)| l > 0)
}

const MAX_ENTRIES: usize = 512;

/// UEFI's memory map, read into memory set aside for it (so it can be read again after
/// leaving the firmware without allocating).
struct MemoryMap {
    buf: u64,
    cap: usize,
    size: usize,
    desc: usize,
}

impl MemoryMap {
    fn new() -> MemoryMap {
        let cap = 64 * 4096;
        MemoryMap { buf: efi().pages(cap / 4096, LOADER_DATA).unwrap_or_else(|| fail("no memory")), cap, size: 0, desc: 48 }
    }

    /// Read it; returns the map's key.
    fn read(&mut self) -> usize {
        let (mut size, mut key, mut desc, mut ver) = (self.cap, 0usize, 0usize, 0u32);
        let s = (efi().bs().get_memory_map)(&mut size, self.buf as *mut MemoryDescriptor, &mut key, &mut desc, &mut ver);
        assert!(s == SUCCESS, "the memory map is too big to read");
        self.size = size;
        self.desc = desc;
        key
    }

    fn ranges(&self) -> impl Iterator<Item = (u64, u64, u32)> + '_ {
        (0..self.size / self.desc).map(move |i| {
            let d = unsafe { &*((self.buf + (i * self.desc) as u64) as *const MemoryDescriptor) };
            (d.physical_start, d.number_of_pages * 4096, d.ty)
        })
    }

    /// The protocol's memory map from UEFI's: types translated, the framebuffer its own,
    /// sorted and joined. Returns how many entries.
    fn convert(&self, out: *mut MemoryMapEntry, fb: (u64, u64), hhdm: u64, ptrs: *mut u64) -> usize {
        let out = unsafe { core::slice::from_raw_parts_mut(out, MAX_ENTRIES) };
        let mut n = 0;
        let fb = (fb.0 & !0xfff, (fb.0 + fb.1 + 0xfff) & !0xfff);
        let mut push = |base: u64, len: u64, ty: u64, out: &mut [MemoryMapEntry]| {
            if len > 0 && n < MAX_ENTRIES {
                out[n] = MemoryMapEntry { base, length: len, ty };
                n += 1;
            }
        };
        for (base, len, ty) in self.ranges() {
            let t = match ty {
                CONVENTIONAL | BOOT_SERVICES_CODE | BOOT_SERVICES_DATA => USABLE,
                LOADER_CODE | LOADER_DATA | THEOS_RECLAIMABLE => BOOTLOADER_RECLAIMABLE,
                THEOS_KERNEL => EXECUTABLE_AND_MODULES,
                ACPI_RECLAIM => ACPI_RECLAIMABLE,
                uefi::ACPI_NVS => proto::ACPI_NVS,
                UNUSABLE => BAD_MEMORY,
                _ => RESERVED,
            };
            // The framebuffer's part (when it's in memory the map lists) as its own.
            let end = base + len;
            if fb.0 < end && fb.1 > base {
                push(base, fb.0.saturating_sub(base).min(len), t, out);
                push(fb.0.max(base), fb.1.min(end) - fb.0.max(base), FRAMEBUFFER_MEMORY, out);
                push(fb.1.min(end), end.saturating_sub(fb.1), t, out);
            } else {
                push(base, len, t, out);
            }
        }
        // The framebuffer itself, when the map doesn't list its memory (a graphics card's).
        if !self.ranges().any(|(b, l, _)| fb.0 < b + l && fb.1 > b) {
            push(fb.0, fb.1 - fb.0, FRAMEBUFFER_MEMORY, out);
        }
        // Sorted (insertion: no allocating now), then neighbours of one type joined.
        let list = &mut out[..n];
        for i in 1..list.len() {
            let mut j = i;
            while j > 0 && list[j - 1].base > list[j].base {
                list.swap(j - 1, j);
                j -= 1;
            }
        }
        let mut m = 0;
        for i in 0..n {
            if m > 0 && out[m - 1].ty == out[i].ty && out[m - 1].base + out[m - 1].length == out[i].base {
                out[m - 1].length += out[i].length;
            } else {
                out[m] = out[i];
                m += 1;
            }
        }
        for (i, e) in out[..m].iter().enumerate() {
            unsafe { *ptrs.add(i) = e as *const MemoryMapEntry as u64 + hhdm };
        }
        m
    }
}
