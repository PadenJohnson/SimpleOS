//! Where a photo's, a song's or a video's bytes come from, for the apps and the desktop's
//! pictures (the Photos app itself runs separately: `apps/media`), and text cut to a width.

use crate::fs::DirEntry;

pub use crate::gfx::{ellipsize, ellipsize_left};

/// Where a file's bytes come from.
#[derive(Clone)]
pub enum Source {
    /// Loaded into memory by the bootloader.
    Memory(&'static [u8]),
    /// A file on a USB drive (read on demand).
    Usb { drive: u32, vol: usize, entry: DirEntry },
    /// A file in Theos's library on the internal disk (and the folder it's in).
    Library { dir: DirEntry, entry: DirEntry },
    /// A file in the boot partition Theos started from.
    #[allow(dead_code)]
    Boot { entry: DirEntry },
}

/// File bytes, either borrowed from memory or freshly read.
pub enum Bytes {
    Static(&'static [u8]),
    Owned(alloc::vec::Vec<u8>),
}

impl core::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Bytes::Static(b) => b,
            Bytes::Owned(v) => v,
        }
    }
}
