//! The boot protocol the kernel speaks (Limine's, base revision 3, documented at
//! github.com/limine-bootloader/limine-protocol): the kernel leaves requests in its image,
//! each a 32-byte ID, a revision and a pointer for the answer; the loader finds them, writes
//! the answers in memory the kernel can see (through the higher-half direct map, HHDM) and
//! points the requests at them. Only what Theos asks for is answered.

/// Every request's ID starts with these two numbers.
const COMMON: [u64; 2] = [0xc7b1dd30df4c8b88, 0x0a82e883a194f07b];
const BASE_REVISION: [u64; 2] = [0xf9562b2d5c95a6c8, 0x6a7b384944536bdc];

pub const FRAMEBUFFER: [u64; 2] = [0x9d5827dcd881dd75, 0xa3148604f6fab11b];
pub const MEMORY_MAP: [u64; 2] = [0x67cf3d9d378a806f, 0xe304acdfc50c3c62];
pub const HHDM: [u64; 2] = [0x48dcf1cb8ad2b852, 0x63984e959a98244b];
pub const STACK_SIZE: [u64; 2] = [0x224ef0460a8e8926, 0xe1cb0fc25f46ea3d];
pub const CMDLINE: [u64; 2] = [0x4b161536e598651e, 0xb390ad4a2f1f303a];
pub const RSDP: [u64; 2] = [0xc5e77b6b397e7b43, 0x27637845accdcf3c];
pub const SMBIOS: [u64; 2] = [0x9e9046f11e095391, 0xaa4a520fefbde5ee];
pub const DATE_AT_BOOT: [u64; 2] = [0x502746e184c088aa, 0xfbc5ec83e6327893];
pub const MP: [u64; 2] = [0x95a67b819a1b857e, 0xa0b61b723b6a73e0];
pub const EXECUTABLE_FILE: [u64; 2] = [0xad97e90e83f1ed67, 0x31eb5d1c5ff23b69];
pub const MODULE: [u64; 2] = [0x3e7e279702be32af, 0xca1c4f3bd1280cee];

/// A request found in the loaded kernel: where it is (its address in the loader's view of
/// memory) and which it is.
#[derive(Clone, Copy)]
pub struct Request {
    pub at: *mut u64,
    pub id: [u64; 2],
}

impl Request {
    /// The kernel's revision of this request (unused for now: Theos asks for revision 0
    /// everywhere but the framebuffer, whose revision only adds the list of modes).
    pub fn set_response(&self, virt: u64) {
        unsafe { self.at.add(5).write_volatile(virt) };
    }
    /// A field after the common part (stack size: 0).
    pub fn extra(&self, i: usize) -> u64 {
        unsafe { self.at.add(6 + i).read_volatile() }
    }
}

/// Look through the loaded kernel (8 bytes at a time) for requests and the base revision.
/// Says whether the kernel's base revision (3 or less) is supported, and marks it so.
pub fn scan(image: &mut [u64], found: &mut alloc::vec::Vec<Request>) -> bool {
    let mut ok = true;
    let n = image.len();
    let mut i = 0;
    while i + 3 < n {
        if image[i] == COMMON[0] && image[i + 1] == COMMON[1] {
            found.push(Request { at: &mut image[i] as *mut u64, id: [image[i + 2], image[i + 3]] });
            i += 4;
            continue;
        }
        if image[i] == BASE_REVISION[0] && image[i + 1] == BASE_REVISION[1] {
            // [magic, "loaded" (magic until the loader says), revision wanted]
            let wanted = image[i + 2];
            if wanted <= 3 {
                image[i + 2] = 0;
                image[i + 1] = 3;
            } else {
                ok = false;
            }
            i += 3;
            continue;
        }
        i += 1;
    }
    ok
}

// ---- answers (as the protocol lays them out) ------------------------------------------------

#[repr(C)]
pub struct MemoryMapResponse {
    pub revision: u64,
    pub entry_ct: u64,
    pub entries: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MemoryMapEntry {
    pub base: u64,
    pub length: u64,
    pub ty: u64,
}

pub const USABLE: u64 = 0;
pub const RESERVED: u64 = 1;
pub const ACPI_RECLAIMABLE: u64 = 2;
pub const ACPI_NVS: u64 = 3;
pub const BAD_MEMORY: u64 = 4;
pub const BOOTLOADER_RECLAIMABLE: u64 = 5;
pub const EXECUTABLE_AND_MODULES: u64 = 6;
pub const FRAMEBUFFER_MEMORY: u64 = 7;

#[repr(C)]
pub struct Value {
    pub revision: u64,
    pub value: u64,
}

#[repr(C)]
pub struct SmbiosResponse {
    pub revision: u64,
    pub entry_32: u64,
    pub entry_64: u64,
}

#[repr(C)]
pub struct ListResponse {
    pub revision: u64,
    pub count: u64,
    pub list: u64,
}

#[repr(C)]
pub struct Framebuffer {
    pub addr: u64,
    pub width: u64,
    pub height: u64,
    pub pitch: u64,
    pub bpp: u16,
    pub memory_model: u8,
    pub red_size: u8,
    pub red_shift: u8,
    pub green_size: u8,
    pub green_shift: u8,
    pub blue_size: u8,
    pub blue_shift: u8,
    pub unused: [u8; 7],
    pub edid_size: u64,
    pub edid: u64,
    pub mode_ct: u64,
    pub modes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VideoMode {
    pub pitch: u64,
    pub width: u64,
    pub height: u64,
    pub bpp: u16,
    pub memory_model: u8,
    pub red_size: u8,
    pub red_shift: u8,
    pub green_size: u8,
    pub green_shift: u8,
    pub blue_size: u8,
    pub blue_shift: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Uuid(pub [u8; 16]);

#[repr(C)]
pub struct File {
    pub revision: u64,
    pub addr: u64,
    pub size: u64,
    pub path: u64,
    pub string: u64,
    pub media_type: u32,
    pub unused: u32,
    pub tftp_ip: u32,
    pub tftp_port: u32,
    pub partition_idx: u32,
    pub mbr_disk_id: u32,
    pub gpt_disk_id: Uuid,
    pub gpt_partition_id: Uuid,
    pub partition_uuid: Uuid,
}

#[repr(C)]
pub struct FileResponse {
    pub revision: u64,
    pub file: u64,
}

/// The other cores, as the protocol lists them (64-bit ARM; on a PC Theos starts them).
#[cfg(target_arch = "aarch64")]
#[repr(C)]
pub struct MpResponse {
    pub revision: u64,
    pub flags: u64,
    pub bsp_mpidr: u64,
    pub cpu_ct: u64,
    pub cpus: u64,
}

#[cfg(target_arch = "aarch64")]
#[repr(C)]
pub struct Cpu {
    pub id: u32,
    pub pad: u32,
    pub mpidr: u64,
    pub reserved: u64,
    pub goto_address: u64,
    pub extra: u64,
}

// ---- memory for the answers -----------------------------------------------------------------

/// A run of pages the answers are put in, one after another: each thing's address in the
/// loader's view (physical) and in the kernel's (+ HHDM).
pub struct Arena {
    pub base: u64,
    pub used: u64,
    pub size: u64,
    pub hhdm: u64,
}

impl Arena {
    /// Room for `size` bytes, 16-aligned: its physical address.
    pub fn take(&mut self, size: u64) -> u64 {
        let at = (self.base + self.used + 15) & !15;
        assert!(at + size <= self.base + self.size, "out of room for the boot answers");
        self.used = at + size - self.base;
        at
    }
    pub fn put<T>(&mut self, v: T) -> (*mut T, u64) {
        let p = self.take(core::mem::size_of::<T>() as u64);
        unsafe { (p as *mut T).write(v) };
        (p as *mut T, p + self.hhdm)
    }
    /// A string, ended by a zero byte: the kernel's address of it.
    pub fn string(&mut self, s: &str) -> u64 {
        let p = self.take(s.len() as u64 + 1);
        unsafe {
            core::ptr::copy_nonoverlapping(s.as_ptr(), p as *mut u8, s.len());
            *((p + s.len() as u64) as *mut u8) = 0;
        }
        p + self.hhdm
    }
    pub fn virt(&self, phys: u64) -> u64 {
        phys + self.hhdm
    }
}
