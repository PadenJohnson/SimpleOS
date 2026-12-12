//! The few parts of UEFI the loader uses: the system table, boot and runtime services, and
//! the protocols for files, the screen, disks and the loaded image. Laid out as the UEFI
//! specification (2.10) defines them; only the functions called are typed, the rest are
//! placeholders that keep the offsets right.

use core::ffi::c_void;

pub type Handle = *mut c_void;
pub type Status = usize;
pub const SUCCESS: Status = 0;
pub const BUFFER_TOO_SMALL: Status = (1 << (usize::BITS - 1)) | 5;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);

pub const LOADED_IMAGE: Guid = Guid(0x5b1b31a1, 0x9562, 0x11d2, [0x8e, 0x3f, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
pub const SIMPLE_FILE_SYSTEM: Guid = Guid(0x964e5b22, 0x6459, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
pub const FILE_INFO: Guid = Guid(0x09576e92, 0x6d3f, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
pub const GRAPHICS_OUTPUT: Guid = Guid(0x9042a9de, 0x23dc, 0x4a38, [0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a]);
pub const EDID_ACTIVE: Guid = Guid(0xbd8c1056, 0x9f36, 0x44ec, [0x92, 0xa8, 0xa6, 0x33, 0x7f, 0x81, 0x79, 0x86]);
pub const EDID_DISCOVERED: Guid = Guid(0x1c0c34f6, 0xd380, 0x41fa, [0xa0, 0x49, 0x8a, 0xd0, 0x6c, 0x1a, 0x66, 0xaa]);
pub const BLOCK_IO: Guid = Guid(0x964e5b21, 0x6459, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
pub const DEVICE_PATH: Guid = Guid(0x09576e91, 0x6d3f, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
pub const ACPI_20: Guid = Guid(0x8868e871, 0xe4f1, 0x11d3, [0xbc, 0x22, 0x00, 0x80, 0xc7, 0x3c, 0x88, 0x81]);
pub const ACPI_10: Guid = Guid(0xeb9d2d30, 0x2d88, 0x11d3, [0x9a, 0x16, 0x00, 0x90, 0x27, 0x3f, 0xc1, 0x4d]);
pub const SMBIOS: Guid = Guid(0xeb9d2d31, 0x2d88, 0x11d3, [0x9a, 0x16, 0x00, 0x90, 0x27, 0x3f, 0xc1, 0x4d]);
pub const SMBIOS3: Guid = Guid(0xf2fd1544, 0x9794, 0x4a2c, [0x99, 0x2e, 0xe5, 0xbb, 0xcf, 0x20, 0xe3, 0x94]);
pub const GLOBAL_VARIABLE: Guid = Guid(0x8be4df61, 0x93ca, 0x11d2, [0xaa, 0x0d, 0x00, 0xe0, 0x98, 0x03, 0x2b, 0x8c]);

#[repr(C)]
pub struct TableHeader {
    pub signature: u64,
    pub revision: u32,
    pub header_size: u32,
    pub crc32: u32,
    pub reserved: u32,
}

#[repr(C)]
pub struct SystemTable {
    pub hdr: TableHeader,
    pub firmware_vendor: *const u16,
    pub firmware_revision: u32,
    pub console_in_handle: Handle,
    pub con_in: *mut c_void,
    pub console_out_handle: Handle,
    pub con_out: *mut TextOutput,
    pub standard_error_handle: Handle,
    pub std_err: *mut TextOutput,
    pub runtime_services: *mut RuntimeServices,
    pub boot_services: *mut BootServices,
    pub number_of_table_entries: usize,
    pub configuration_table: *const ConfigurationTable,
}

#[repr(C)]
pub struct ConfigurationTable {
    pub vendor_guid: Guid,
    pub vendor_table: *mut c_void,
}

#[repr(C)]
pub struct TextOutput {
    pub reset: extern "efiapi" fn(*mut TextOutput, bool) -> Status,
    pub output_string: extern "efiapi" fn(*mut TextOutput, *const u16) -> Status,
}

type Unused = usize;

#[repr(C)]
pub struct BootServices {
    pub hdr: TableHeader,
    pub raise_tpl: Unused,
    pub restore_tpl: Unused,
    pub allocate_pages: extern "efiapi" fn(u32, u32, usize, *mut u64) -> Status,
    pub free_pages: extern "efiapi" fn(u64, usize) -> Status,
    pub get_memory_map: extern "efiapi" fn(*mut usize, *mut MemoryDescriptor, *mut usize, *mut usize, *mut u32) -> Status,
    pub allocate_pool: extern "efiapi" fn(u32, usize, *mut *mut u8) -> Status,
    pub free_pool: extern "efiapi" fn(*mut u8) -> Status,
    pub create_event: Unused,
    pub set_timer: Unused,
    pub wait_for_event: Unused,
    pub signal_event: Unused,
    pub close_event: Unused,
    pub check_event: Unused,
    pub install_protocol_interface: Unused,
    pub reinstall_protocol_interface: Unused,
    pub uninstall_protocol_interface: Unused,
    pub handle_protocol: extern "efiapi" fn(Handle, *const Guid, *mut *mut c_void) -> Status,
    pub reserved: Unused,
    pub register_protocol_notify: Unused,
    pub locate_handle: Unused,
    pub locate_device_path: extern "efiapi" fn(*const Guid, *mut *mut DevicePath, *mut Handle) -> Status,
    pub install_configuration_table: Unused,
    pub load_image: Unused,
    pub start_image: Unused,
    pub exit: Unused,
    pub unload_image: Unused,
    pub exit_boot_services: extern "efiapi" fn(Handle, usize) -> Status,
    pub get_next_monotonic_count: Unused,
    pub stall: extern "efiapi" fn(usize) -> Status,
    pub set_watchdog_timer: extern "efiapi" fn(usize, u64, usize, *const u16) -> Status,
    pub connect_controller: Unused,
    pub disconnect_controller: Unused,
    pub open_protocol: Unused,
    pub close_protocol: Unused,
    pub open_protocol_information: Unused,
    pub protocols_per_handle: Unused,
    pub locate_handle_buffer: extern "efiapi" fn(u32, *const Guid, *mut c_void, *mut usize, *mut *mut Handle) -> Status,
    pub locate_protocol: extern "efiapi" fn(*const Guid, *mut c_void, *mut *mut c_void) -> Status,
}

#[repr(C)]
pub struct RuntimeServices {
    pub hdr: TableHeader,
    pub get_time: extern "efiapi" fn(*mut Time, *mut c_void) -> Status,
    pub set_time: Unused,
    pub get_wakeup_time: Unused,
    pub set_wakeup_time: Unused,
    pub set_virtual_address_map: Unused,
    pub convert_pointer: Unused,
    pub get_variable: extern "efiapi" fn(*const u16, *const Guid, *mut u32, *mut usize, *mut c_void) -> Status,
}

#[repr(C)]
#[derive(Default)]
pub struct Time {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub pad1: u8,
    pub nanosecond: u32,
    pub time_zone: i16,
    pub daylight: u8,
    pub pad2: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MemoryDescriptor {
    pub ty: u32,
    pub physical_start: u64,
    pub virtual_start: u64,
    pub number_of_pages: u64,
    pub attribute: u64,
}

// UEFI's memory types.
pub const LOADER_CODE: u32 = 1;
pub const LOADER_DATA: u32 = 2;
pub const BOOT_SERVICES_CODE: u32 = 3;
pub const BOOT_SERVICES_DATA: u32 = 4;
pub const CONVENTIONAL: u32 = 7;
pub const UNUSABLE: u32 = 8;
pub const ACPI_RECLAIM: u32 = 9;
pub const ACPI_NVS: u32 = 10;
/// The loader's own types (the range UEFI leaves to operating system loaders): the kernel and
/// what it was given (files), and what's the loader's but stays in use (page tables, the
/// kernel's stack, the answers).
pub const THEOS_KERNEL: u32 = 0x8000_0001;
pub const THEOS_RECLAIMABLE: u32 = 0x8000_0002;

#[repr(C)]
pub struct LoadedImage {
    pub revision: u32,
    pub parent_handle: Handle,
    pub system_table: *mut SystemTable,
    pub device_handle: Handle,
    pub file_path: *mut DevicePath,
    pub reserved: *mut c_void,
    pub load_options_size: u32,
    pub load_options: *mut c_void,
    pub image_base: *mut c_void,
    pub image_size: u64,
}

#[repr(C)]
pub struct DevicePath {
    pub ty: u8,
    pub sub_type: u8,
    pub length: [u8; 2],
}

#[repr(C)]
pub struct SimpleFileSystem {
    pub revision: u64,
    pub open_volume: extern "efiapi" fn(*mut SimpleFileSystem, *mut *mut File) -> Status,
}

#[repr(C)]
pub struct File {
    pub revision: u64,
    pub open: extern "efiapi" fn(*mut File, *mut *mut File, *const u16, u64, u64) -> Status,
    pub close: extern "efiapi" fn(*mut File) -> Status,
    pub delete: Unused,
    pub read: extern "efiapi" fn(*mut File, *mut usize, *mut c_void) -> Status,
    pub write: Unused,
    pub get_position: Unused,
    pub set_position: Unused,
    pub get_info: extern "efiapi" fn(*mut File, *const Guid, *mut usize, *mut c_void) -> Status,
}

#[repr(C)]
pub struct GraphicsOutput {
    pub query_mode: extern "efiapi" fn(*mut GraphicsOutput, u32, *mut usize, *mut *mut ModeInfo) -> Status,
    pub set_mode: extern "efiapi" fn(*mut GraphicsOutput, u32) -> Status,
    pub blt: Unused,
    pub mode: *mut GraphicsMode,
}

#[repr(C)]
pub struct GraphicsMode {
    pub max_mode: u32,
    pub mode: u32,
    pub info: *mut ModeInfo,
    pub size_of_info: usize,
    pub frame_buffer_base: u64,
    pub frame_buffer_size: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ModeInfo {
    pub version: u32,
    pub horizontal_resolution: u32,
    pub vertical_resolution: u32,
    /// 0: RGB in bytes (red first), 1: BGR (blue first, the usual), 2: by masks, 3: none.
    pub pixel_format: u32,
    pub red_mask: u32,
    pub green_mask: u32,
    pub blue_mask: u32,
    pub reserved_mask: u32,
    pub pixels_per_scan_line: u32,
}

#[repr(C)]
pub struct Edid {
    pub size: u32,
    pub edid: *const u8,
}

#[repr(C)]
pub struct BlockIo {
    pub revision: u64,
    pub media: *const BlockMedia,
    pub reset: Unused,
    pub read_blocks: extern "efiapi" fn(*mut BlockIo, u32, u64, usize, *mut c_void) -> Status,
}

#[repr(C)]
pub struct BlockMedia {
    pub media_id: u32,
    pub removable_media: u8,
    pub media_present: u8,
    pub logical_partition: u8,
    pub read_only: u8,
    pub write_caching: u8,
    pub block_size: u32,
    pub io_align: u32,
    pub last_block: u64,
}

/// The firmware's services, kept for the loader's whole life (until it leaves them).
pub struct Efi {
    pub image: Handle,
    pub st: *mut SystemTable,
}

impl Efi {
    pub fn bs(&self) -> &BootServices {
        unsafe { &*(*self.st).boot_services }
    }
    pub fn rt(&self) -> &RuntimeServices {
        unsafe { &*(*self.st).runtime_services }
    }

    /// Words on the firmware's screen (before the kernel starts).
    pub fn print(&self, s: &str) {
        let out = unsafe { (*self.st).con_out };
        if out.is_null() {
            return;
        }
        let mut buf = [0u16; 160];
        let mut n = 0;
        for c in s.chars() {
            if c == '\n' {
                buf[n] = '\r' as u16;
                n += 1;
            }
            buf[n] = if (c as u32) < 0x10000 { c as u16 } else { '?' as u16 };
            n += 1;
            if n >= buf.len() - 3 {
                buf[n] = 0;
                unsafe { ((*out).output_string)(out, buf.as_ptr()) };
                n = 0;
            }
        }
        buf[n] = 0;
        unsafe { ((*out).output_string)(out, buf.as_ptr()) };
    }

    /// `pages` 4 KiB pages anywhere, of memory type `ty`, zeroed. Physical address (UEFI maps
    /// memory one to one).
    pub fn pages(&self, pages: usize, ty: u32) -> Option<u64> {
        let mut addr = 0u64;
        // (0: anywhere.)
        if (self.bs().allocate_pages)(0, ty, pages, &mut addr) != SUCCESS {
            return None;
        }
        unsafe { core::ptr::write_bytes(addr as *mut u8, 0, pages * 4096) };
        Some(addr)
    }

    /// Pages below `max` (inclusive), for things that must be low.
    pub fn pages_below(&self, pages: usize, ty: u32, max: u64) -> Option<u64> {
        let mut addr = max;
        // (1: at or below the address given.)
        if (self.bs().allocate_pages)(1, ty, pages, &mut addr) != SUCCESS {
            return None;
        }
        unsafe { core::ptr::write_bytes(addr as *mut u8, 0, pages * 4096) };
        Some(addr)
    }

    pub fn protocol<T>(&self, handle: Handle, guid: &Guid) -> Option<*mut T> {
        let mut p: *mut c_void = core::ptr::null_mut();
        ((self.bs().handle_protocol)(handle, guid, &mut p) == SUCCESS && !p.is_null()).then_some(p as *mut T)
    }

    pub fn locate<T>(&self, guid: &Guid) -> Option<*mut T> {
        let mut p: *mut c_void = core::ptr::null_mut();
        ((self.bs().locate_protocol)(guid, core::ptr::null_mut(), &mut p) == SUCCESS && !p.is_null()).then_some(p as *mut T)
    }

    /// The firmware's table with this GUID (ACPI, SMBIOS), if it has one.
    pub fn config_table(&self, guid: &Guid) -> Option<u64> {
        let st = unsafe { &*self.st };
        (0..st.number_of_table_entries).find_map(|i| {
            let t = unsafe { &*st.configuration_table.add(i) };
            (t.vendor_guid == *guid).then_some(t.vendor_table as u64)
        })
    }

    /// Secure Boot on? (The firmware's "SecureBoot" variable is 1.)
    pub fn secure_boot(&self) -> bool {
        let name: [u16; 11] = [b'S' as u16, b'e' as u16, b'c' as u16, b'u' as u16, b'r' as u16, b'e' as u16, b'B' as u16, b'o' as u16, b'o' as u16, b't' as u16, 0];
        let mut v = 0u8;
        let mut size = 1usize;
        let mut attrs = 0u32;
        (self.rt().get_variable)(name.as_ptr(), &GLOBAL_VARIABLE, &mut attrs, &mut size, &mut v as *mut u8 as *mut c_void) == SUCCESS && v == 1
    }
}
