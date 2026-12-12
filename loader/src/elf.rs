//! The kernel's file: a 64-bit ELF executable linked at fixed addresses in the upper half.

use alloc::vec::Vec;

pub struct Segment {
    pub offset: u64,
    pub vaddr: u64,
    pub filesz: u64,
    pub memsz: u64,
    /// ELF's flags: 1 executable, 2 writable, 4 readable.
    pub flags: u32,
}

pub struct Elf {
    pub entry: u64,
    pub segments: Vec<Segment>,
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// The ELF machine this loader starts (62: x86-64, 183: 64-bit ARM).
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
const MACHINE: u16 = 62;
#[cfg(target_arch = "aarch64")]
const MACHINE: u16 = 183;

pub fn parse(b: &[u8]) -> Result<Elf, &'static str> {
    if b.len() < 64 || &b[..4] != b"\x7fELF" || b[4] != 2 || b[5] != 1 {
        return Err("the kernel isn't a 64-bit ELF file");
    }
    if u16_at(b, 18) != MACHINE {
        return Err("the kernel is for another kind of processor");
    }
    let (phoff, phentsize, phnum) = (u64_at(b, 32) as usize, u16_at(b, 54) as usize, u16_at(b, 56) as usize);
    let mut segments = Vec::new();
    for i in 0..phnum {
        let o = phoff + i * phentsize;
        if o + 56 > b.len() {
            return Err("the kernel's program headers are cut short");
        }
        // PT_LOAD
        if u32_at(b, o) != 1 {
            continue;
        }
        let s = Segment { flags: u32_at(b, o + 4), offset: u64_at(b, o + 8), vaddr: u64_at(b, o + 16), filesz: u64_at(b, o + 32), memsz: u64_at(b, o + 40) };
        if s.offset + s.filesz > b.len() as u64 || s.filesz > s.memsz {
            return Err("a part of the kernel lies past the file's end");
        }
        segments.push(s);
    }
    if segments.is_empty() {
        return Err("the kernel has nothing to load");
    }
    Ok(Elf { entry: u64_at(b, 24), segments })
}

impl Elf {
    /// The lowest and highest addresses the kernel takes (page-rounded).
    pub fn span(&self) -> (u64, u64) {
        let lo = self.segments.iter().map(|s| s.vaddr).min().unwrap() & !0xfff;
        let hi = self.segments.iter().map(|s| s.vaddr + s.memsz).max().unwrap();
        (lo, (hi + 0xfff) & !0xfff)
    }
}
