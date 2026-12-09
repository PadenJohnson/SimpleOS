//! ZIP archives: the container of .docx, .xlsx and .epub files, and the .zip files that Files
//! unpacks and makes.
//!
//! Reading goes by the archive's directory (at its end): `find_directory` says where it is
//! from the archive's last bytes, `members` lists it, and a member is unpacked from its own
//! bytes (`data_start`, `unpack`), so a big archive never has to be in memory whole. `read`
//! does all of that for a small one that is. Stored and deflated members; ZIP64 directories;
//! names in UTF-8 or the old DOS character set. Not password-protected members.
//!
//! Writing: `Writer`, a member at a time (`write` for a handful at once).

use alloc::string::String;
use alloc::vec::Vec;

use crate::math::check::crc32;

fn le16(b: &[u8], o: usize) -> Result<usize, &'static str> {
    b.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]]) as usize).ok_or("Damaged zip")
}
fn le32(b: &[u8], o: usize) -> Result<u64, &'static str> {
    b.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as u64).ok_or("Damaged zip")
}
fn le64(b: &[u8], o: usize) -> Result<u64, &'static str> {
    b.get(o..o + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap())).ok_or("Damaged zip")
}

/// How much of an archive's end `find_directory` may need.
pub const TAIL: u64 = 22 + 65535 + 20;

/// Where an archive's directory is, and how many members it lists.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Directory {
    pub at: u64,
    pub len: u64,
    pub count: u64,
}

/// One member, as the directory lists it.
#[derive(Clone, Debug)]
pub struct Member {
    /// Its path as the archive gives it ('/' between folders).
    pub name: String,
    pub is_dir: bool,
    /// 0 stored, 8 deflated; anything else can't be unpacked.
    pub method: u16,
    pub packed: u64,
    pub size: u64,
    /// Where its local header is in the archive.
    pub local: u64,
    pub crc: u32,
    pub encrypted: bool,
}

/// The upper half of the old DOS character set (code page 437), which names are in when an
/// archive doesn't say they're UTF-8.
const CP437: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '⌐',
    '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙',
    '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²',
    '■', '\u{a0}',
];

fn name_of(raw: &[u8], utf8: bool) -> String {
    match core::str::from_utf8(raw) {
        Ok(s) => String::from(s),
        Err(_) if utf8 => String::from_utf8_lossy(raw).into_owned(),
        Err(_) => raw.iter().map(|&b| if b < 128 { b as char } else { CP437[b as usize - 128] }).collect(),
    }
}

/// Where the directory is, from the archive's last bytes (`tail`: its last `TAIL` bytes, or
/// all of it if it's shorter) and its whole length.
pub fn find_directory(tail: &[u8], len: u64) -> Result<Directory, &'static str> {
    let base = len - tail.len() as u64;
    let min = tail.len().saturating_sub(22 + 65535);
    let eocd = (min..tail.len().saturating_sub(21)).rev().find(|&i| tail[i..].starts_with(&[0x50, 0x4B, 0x05, 0x06])).ok_or("Not a zip file")?;
    let mut d = Directory { count: le16(tail, eocd + 10)? as u64, len: le32(tail, eocd + 12)?, at: le32(tail, eocd + 16)? };
    if d.count == 0xFFFF || d.len == 0xFFFF_FFFF || d.at == 0xFFFF_FFFF {
        // ZIP64: a locator just before says where the real end record is.
        let loc = eocd.checked_sub(20).filter(|&l| tail[l..].starts_with(&[0x50, 0x4B, 0x06, 0x07])).ok_or("Damaged zip")?;
        let rec = le64(tail, loc + 8)?.checked_sub(base).ok_or("The file is too big")? as usize;
        if !tail.get(rec..).is_some_and(|s| s.starts_with(&[0x50, 0x4B, 0x06, 0x06])) {
            return Err("Damaged zip");
        }
        d = Directory { count: le64(tail, rec + 32)?, len: le64(tail, rec + 40)?, at: le64(tail, rec + 48)? };
    }
    if d.at.checked_add(d.len).is_none_or(|end| end > len) {
        return Err("Damaged zip");
    }
    Ok(d)
}

/// The members a directory lists (`dir`: the directory's bytes).
pub fn members(dir: &[u8], count: u64) -> Result<Vec<Member>, &'static str> {
    let mut out = Vec::new();
    let mut p = 0usize;
    for _ in 0..count {
        if !dir.get(p..).is_some_and(|s| s.starts_with(&[0x50, 0x4B, 0x01, 0x02])) {
            return Err("Damaged zip directory");
        }
        let flags = le16(dir, p + 8)?;
        let (nlen, xlen, clen) = (le16(dir, p + 28)?, le16(dir, p + 30)?, le16(dir, p + 32)?);
        let mut m = Member {
            name: name_of(dir.get(p + 46..p + 46 + nlen).ok_or("Damaged zip")?, flags & 0x800 != 0),
            is_dir: false,
            method: le16(dir, p + 10)? as u16,
            crc: le32(dir, p + 16)? as u32,
            packed: le32(dir, p + 20)?,
            size: le32(dir, p + 24)?,
            local: le32(dir, p + 42)?,
            encrypted: flags & 1 != 0,
        };
        // ZIP64: the sizes and place that didn't fit are in an extra field, in this order.
        let extra = dir.get(p + 46 + nlen..p + 46 + nlen + xlen).ok_or("Damaged zip")?;
        let mut x = 0;
        while x + 4 <= extra.len() {
            let (id, n) = (le16(extra, x)?, le16(extra, x + 2)?);
            if id == 1 {
                let mut q = x + 4;
                for v in [&mut m.size, &mut m.packed, &mut m.local] {
                    if *v == 0xFFFF_FFFF {
                        *v = le64(extra, q)?;
                        q += 8;
                    }
                }
            }
            x += 4 + n;
        }
        m.is_dir = m.name.ends_with('/') || m.name.ends_with('\\');
        p += 46 + nlen + xlen + clen;
        out.push(m);
    }
    Ok(out)
}

/// How many bytes of a member's local header `data_start` needs.
pub const LOCAL: usize = 30;

/// Where a member's packed bytes start in the archive, from its local header's first bytes.
pub fn data_start(m: &Member, local: &[u8]) -> Result<u64, &'static str> {
    if !local.starts_with(&[0x50, 0x4B, 0x03, 0x04]) {
        return Err("Damaged zip");
    }
    Ok(m.local + (LOCAL + le16(local, 26)? + le16(local, 28)?) as u64)
}

/// A member's contents from its packed bytes. With `check`, they must be the length and have
/// the check sum the directory says.
pub fn unpack(m: &Member, packed: &[u8], check: bool) -> Result<Vec<u8>, &'static str> {
    if m.encrypted {
        return Err("The file is password protected");
    }
    let bytes = match m.method {
        0 => packed.to_vec(),
        8 => miniz_oxide::inflate::decompress_to_vec_with_limit(packed, if check { m.size as usize } else { (m.size as usize).max(1) * 2 + 1024 }).map_err(|_| "Damaged zip data")?,
        _ => return Err("Unsupported zip compression"),
    };
    if check && (bytes.len() as u64 != m.size || crc32(&bytes) != m.crc) {
        return Err("Damaged zip data");
    }
    Ok(bytes)
}

/// A member's path made safe to make here: no way out of the folder it's unpacked into
/// ("..", a drive letter, a path from the root), and no character a file name can't have.
/// None if nothing is left or it tries to climb out.
pub fn safe_path(name: &str) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for part in name.split(['/', '\\']) {
        if part == ".." {
            return None;
        }
        // (A name can't end in a dot or a space; "." and empty parts say nothing.)
        let part = part.trim_end_matches(['.', ' ']);
        if part.is_empty() {
            continue;
        }
        parts.push(part.chars().take(200).map(|c| if c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect());
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// All members: (path, contents). Fails on password-protected ones and unknown compression.
pub fn read(b: &[u8]) -> Result<Vec<(String, Vec<u8>)>, &'static str> {
    let tail = &b[b.len().saturating_sub(TAIL as usize)..];
    let d = find_directory(tail, b.len() as u64)?;
    let dir = b.get(d.at as usize..(d.at + d.len) as usize).ok_or("Damaged zip")?;
    let mut out = Vec::new();
    for m in members(dir, d.count)? {
        if m.encrypted {
            return Err("The file is password protected");
        }
        if m.name.ends_with('/') {
            continue;
        }
        let start = data_start(&m, b.get(m.local as usize..).ok_or("Damaged zip")?)? as usize;
        let data = b.get(start..start + m.packed as usize).ok_or("Damaged zip")?;
        out.push((m.name.clone(), unpack(&m, data, false)?));
    }
    Ok(out)
}

/// Kinds of file that are packed already (pictures, sound, films, other archives): trying to
/// pack them again only takes time.
fn packed_already(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or("");
    ["jpg", "jpeg", "png", "gif", "webp", "heic", "avif", "mp3", "m4a", "aac", "ogg", "opus", "flac", "mp4", "m4v", "mov", "mkv", "webm", "avi", "mpg", "zip", "docx", "xlsx", "pptx", "odt", "epub", "gz", "xz", "7z", "rar", "zim"].iter().any(|e| ext.eq_ignore_ascii_case(e))
}

/// An archive being made, a member at a time.
pub struct Writer {
    out: Vec<u8>,
    central: Vec<u8>,
    count: usize,
    time: u16,
    date: u16,
}

impl Writer {
    /// `stamp`: the date and time for the members, as FAT keeps them (`rtc::fat_timestamp`).
    pub fn new(stamp: u32) -> Writer {
        Writer { out: Vec::new(), central: Vec::new(), count: 0, time: (stamp & 0xFFFF) as u16, date: (stamp >> 16) as u16 }
    }

    /// The archive's length so far (without its directory).
    pub fn len(&self) -> usize {
        self.out.len() + self.central.len() + 22
    }

    fn put(&mut self, name: &str, data: &[u8], packed: Option<&[u8]>) {
        let body = packed.unwrap_or(data);
        let crc = crc32(data);
        let off = self.out.len() as u32;
        let (time, date, method) = (self.time, self.date, if packed.is_some() { 8u16 } else { 0 });
        let header = |sig: u32, central_dir: bool, buf: &mut Vec<u8>| {
            buf.extend_from_slice(&sig.to_le_bytes());
            if central_dir {
                buf.extend_from_slice(&20u16.to_le_bytes()); // made by
            }
            buf.extend_from_slice(&20u16.to_le_bytes()); // needed
            buf.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 names
            buf.extend_from_slice(&method.to_le_bytes());
            buf.extend_from_slice(&time.to_le_bytes());
            buf.extend_from_slice(&date.to_le_bytes());
            buf.extend_from_slice(&crc.to_le_bytes());
            buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
            buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
            buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes()); // extra
        };
        header(0x0403_4B50, false, &mut self.out);
        self.out.extend_from_slice(name.as_bytes());
        self.out.extend_from_slice(body);
        header(0x0201_4B50, true, &mut self.central);
        self.central.extend_from_slice(&0u16.to_le_bytes()); // comment
        self.central.extend_from_slice(&0u16.to_le_bytes()); // disk
        self.central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        self.central.extend_from_slice(&(if name.ends_with('/') { 0x10u32 } else { 0 }).to_le_bytes()); // external attrs: a folder
        self.central.extend_from_slice(&off.to_le_bytes());
        self.central.extend_from_slice(name.as_bytes());
        self.count += 1;
    }

    /// Whether another member of `size` bytes still fits (this plain form of archive holds
    /// 65,535 members and 4 GiB).
    pub fn fits(&self, size: u64) -> bool {
        self.count < 0xFFFE && self.len() as u64 + size + 200 < 0xFFFF_0000
    }

    /// A file, packed if that makes it smaller (not tried for kinds that are packed already).
    pub fn add(&mut self, path: &str, data: &[u8]) {
        let packed = (!packed_already(path) && data.len() > 16).then(|| miniz_oxide::deflate::compress_to_vec(data, 6)).filter(|p| p.len() < data.len());
        self.put(path, data, packed.as_deref());
    }

    /// An empty folder (`path` without a '/' at its end).
    pub fn add_folder(&mut self, path: &str) {
        let mut name = String::from(path);
        name.push('/');
        self.put(&name, &[], None);
    }

    pub fn finish(mut self) -> Vec<u8> {
        let cd_off = self.out.len() as u32;
        self.out.extend_from_slice(&self.central);
        self.out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
        self.out.extend_from_slice(&[0, 0, 0, 0]);
        self.out.extend_from_slice(&(self.count as u16).to_le_bytes());
        self.out.extend_from_slice(&(self.count as u16).to_le_bytes());
        self.out.extend_from_slice(&(self.central.len() as u32).to_le_bytes());
        self.out.extend_from_slice(&cd_off.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.out
    }
}

/// Build a zip with every member deflated.
pub fn write(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = Writer::new(crate::rtc::fat_timestamp());
    for (name, data) in files {
        let packed = miniz_oxide::deflate::compress_to_vec(data, 6);
        w.put(name, data, Some(&packed));
    }
    w.finish()
}
