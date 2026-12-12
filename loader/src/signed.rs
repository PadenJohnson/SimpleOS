//! A signed kernel: the kernel file with 128 bytes added at its end (which nothing else in an
//! ELF file points at, so other boot loaders start it as before):
//!
//! | bytes | what |
//! |---|---|
//! | 8 | "THEOSSIG" |
//! | 8 | how many bytes before this are signed (the whole kernel), little-endian |
//! | 32 | the Ed25519 public key it was signed with |
//! | 16 | zeros (room for later) |
//! | 64 | the Ed25519 signature of those bytes |
//!
//! The boot loader carries the public key it trusts (`KEY_MARK` and the 32 bytes after it,
//! written in by `mkimg sign-loader`); with Secure Boot on it starts only a kernel that key
//! signed.

// (Shared: the boot loader, mkimg and Theos each use a part.)
#![allow(dead_code)]

pub const MAGIC: &[u8; 8] = b"THEOSSIG";
pub const TRAILER: usize = 128;
/// In the boot loader: these 32 bytes, then the trusted key (zeros: none yet).
pub const KEY_MARK: &[u8; 32] = b"Theos kernel signing key (v1)..\0";

pub struct Signature {
    pub key: [u8; 32],
    pub sig: [u8; 64],
}

/// The kernel without its signature, and the signature (None if it has none).
pub fn split(file: &[u8]) -> (&[u8], Option<Signature>) {
    if file.len() < TRAILER {
        return (file, None);
    }
    let (data, t) = file.split_at(file.len() - TRAILER);
    if &t[..8] != MAGIC || u64::from_le_bytes(t[8..16].try_into().unwrap()) != data.len() as u64 {
        return (file, None);
    }
    let mut s = Signature { key: [0; 32], sig: [0; 64] };
    s.key.copy_from_slice(&t[16..48]);
    s.sig.copy_from_slice(&t[64..128]);
    (data, Some(s))
}

/// The trailer for `data` signed with secret key `seed`.
pub fn trailer(seed: &[u8; 32], data: &[u8]) -> [u8; TRAILER] {
    let mut t = [0u8; TRAILER];
    t[..8].copy_from_slice(MAGIC);
    t[8..16].copy_from_slice(&(data.len() as u64).to_le_bytes());
    t[16..48].copy_from_slice(&crate::ed25519::public_key(seed));
    t[64..].copy_from_slice(&crate::ed25519::sign(seed, &[data]));
    t
}

/// Whether `file` is signed by `key`.
pub fn signed_by(file: &[u8], key: &[u8; 32]) -> bool {
    match split(file) {
        (data, Some(s)) => s.key == *key && crate::ed25519::verify(key, &[data], &s.sig),
        _ => false,
    }
}

/// The key a boot loader trusts (None: it has the mark but no key yet, or no mark).
pub fn loader_key(efi: &[u8]) -> Option<[u8; 32]> {
    let at = efi.windows(KEY_MARK.len()).position(|w| w == KEY_MARK)? + KEY_MARK.len();
    let k: [u8; 32] = efi.get(at..at + 32)?.try_into().ok()?;
    (k != [0; 32]).then_some(k)
}
