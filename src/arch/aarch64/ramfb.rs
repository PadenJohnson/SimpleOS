//! QEMU's plain framebuffer on its 64-bit ARM "virt" machine ("ramfb"): a picture in ordinary
//! memory that QEMU shows, at whatever size the system asks for through QEMU's firmware
//! configuration interface (fw_cfg). The firmware offers only 640x480, 800x600 and 1024x768;
//! asking for a size here is how Theos shows any other (1600x900 for its screenshots, say)
//! without a restart, as it does with the Bochs VBE card on a PC. Only on QEMU (its SMBIOS
//! says so): on a real board that address is memory.

use spin::Mutex;

use crate::memory::Dma;

/// Where the "virt" machine puts fw_cfg: data (+0), selector (+8, 16 bits big-endian), DMA
/// address (+16, 64 bits big-endian; writing the low half starts it).
const FW_CFG: u64 = 0x0902_0000;
const SEL_SIGNATURE: u16 = 0x0000;
const SEL_ID: u16 = 0x0001;
const SEL_FILE_DIR: u16 = 0x0019;
const DMA_ERROR: u32 = 0x01;
const DMA_SELECT: u32 = 0x08;
const DMA_WRITE: u32 = 0x10;
/// XRGB8888, as the picture is laid out (little-endian "XR24").
const FOURCC_XRGB8888: u32 = u32::from_le_bytes(*b"XR24");

struct Ramfb {
    regs: u64,
    /// The "etc/ramfb" file's selector.
    select: u16,
    /// The picture's memory (kept: QEMU reads it until told otherwise).
    picture: Option<Dma>,
}

unsafe impl Send for Ramfb {}

/// None: not looked yet; Some(None): not there.
static RAMFB: Mutex<Option<Option<Ramfb>>> = Mutex::new(None);

fn select(regs: u64, s: u16) {
    unsafe { core::ptr::write_volatile((regs + 8) as *mut u16, s.to_be()) };
}

fn read_bytes(regs: u64, out: &mut [u8]) {
    for b in out.iter_mut() {
        *b = unsafe { core::ptr::read_volatile(regs as *const u8) };
    }
}

fn find() -> Option<Ramfb> {
    let qemu = crate::smbios::get().is_some_and(|b| b.system_maker.trim() == "QEMU");
    if !qemu {
        return None;
    }
    let regs = crate::mmio::map_mmio(FW_CFG, 0x1000);
    let mut sig = [0u8; 4];
    select(regs, SEL_SIGNATURE);
    read_bytes(regs, &mut sig);
    if &sig != b"QEMU" {
        return None;
    }
    // (Writing needs the DMA interface: bit 1 of the feature bits.)
    let mut id = [0u8; 4];
    select(regs, SEL_ID);
    read_bytes(regs, &mut id);
    if u32::from_le_bytes(id) & 2 == 0 {
        return None;
    }
    let mut count = [0u8; 4];
    select(regs, SEL_FILE_DIR);
    read_bytes(regs, &mut count);
    for _ in 0..u32::from_be_bytes(count).min(4096) {
        // size (4), select (2), reserved (2), name (56)
        let mut e = [0u8; 64];
        read_bytes(regs, &mut e);
        let name = &e[8..];
        let len = name.iter().position(|&c| c == 0).unwrap_or(56);
        if &name[..len] == b"etc/ramfb" {
            return Some(Ramfb { regs, select: u16::from_be_bytes([e[4], e[5]]), picture: None });
        }
    }
    None
}

/// Whether there's a ramfb Theos can size itself (looked for the first time it's asked).
pub fn present() -> bool {
    let mut g = RAMFB.lock();
    if g.is_none() {
        let found = find();
        if found.is_some() {
            kprintln!("display: QEMU's ramfb: resolution changes need no restart");
        }
        *g = Some(found);
    }
    matches!(*g, Some(Some(_)))
}

/// Show a w x h picture at 32 bits: where it is (cached memory, which QEMU reads as it is)
/// and its row length.
pub fn switch(w: u32, h: u32) -> Option<(*mut u8, usize)> {
    let mut g = RAMFB.lock();
    let r = g.as_mut()?.as_mut()?;
    if !(16..=4096).contains(&w) || !(16..=4096).contains(&h) {
        return None;
    }
    let pitch = w as usize * 4;
    let size = pitch * h as usize;
    // A bigger picture than before: new memory (the old one is kept until QEMU has moved on).
    let old = match &r.picture {
        Some(p) if p.len() >= size => None,
        _ => r.picture.replace(Dma::new(size, 4096)),
    };
    let pic = r.picture.as_ref()?;
    // The configuration, big-endian: address, format, flags, width, height, row length; and
    // after it the DMA request that hands it over: control, length, where the data is.
    let mut cfg = Dma::new(48, 64);
    let data = cfg.phys();
    {
        let b = cfg.bytes_mut();
        b[0..8].copy_from_slice(&pic.phys().to_be_bytes());
        b[8..12].copy_from_slice(&FOURCC_XRGB8888.to_be_bytes());
        b[12..16].copy_from_slice(&0u32.to_be_bytes());
        b[16..20].copy_from_slice(&w.to_be_bytes());
        b[20..24].copy_from_slice(&h.to_be_bytes());
        b[24..28].copy_from_slice(&(pitch as u32).to_be_bytes());
        let control = ((r.select as u32) << 16) | DMA_SELECT | DMA_WRITE;
        b[32..36].copy_from_slice(&control.to_be_bytes());
        b[36..40].copy_from_slice(&28u32.to_be_bytes());
        b[40..48].copy_from_slice(&data.to_be_bytes());
    }
    let req = data + 32;
    unsafe {
        core::arch::asm!("dsb sy");
        core::ptr::write_volatile((r.regs + 16) as *mut u32, ((req >> 32) as u32).to_be());
        core::ptr::write_volatile((r.regs + 20) as *mut u32, (req as u32).to_be());
        core::arch::asm!("dsb sy");
    }
    // QEMU does it before the write returns; the control word is then 0 (or has the error bit).
    let done = u32::from_be_bytes(cfg.bytes()[32..36].try_into().ok()?);
    drop(old);
    if done & DMA_ERROR != 0 {
        kprintln!("display: ramfb refused {}x{}", w, h);
        return None;
    }
    Some((pic.ptr::<u8>(), pitch))
}
