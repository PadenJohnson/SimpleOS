//! ZIM files: Wikipedia (and other sites) packed for reading offline, as Kiwix makes them.
//! A header, a list of entries sorted by path, a title index, and clusters of articles and
//! pictures compressed with zstd (since 2021) or xz (before). The file is read in pieces as
//! needed, so a 100 GB Wikipedia on a USB drive opens as quickly as a small one.

use alloc::string::String;
use alloc::vec::Vec;

/// Where a ZIM file's bytes come from.
pub trait At {
    fn at(&mut self, off: u64, len: usize) -> Option<Vec<u8>>;
}

pub enum Kind {
    /// The entry this one leads to.
    Redirect(u32),
    Blob { mime: u16, cluster: u32, blob: u32 },
    Other,
}

pub struct Entry {
    pub ns: u8,
    pub url: String,
    pub title: String,
    pub kind: Kind,
}

impl Entry {
    /// The title shown for it (the path when it has none).
    pub fn name(&self) -> String {
        if self.title.is_empty() { self.url.replace('_', " ") } else { self.title.clone() }
    }
}

const BLOCK: u64 = 4096;

pub struct Zim {
    pub entries: u32,
    clusters: u32,
    url_ptr: u64,
    title_ptr: Option<u64>,
    cluster_ptr: u64,
    end: u64,
    mimes: Vec<String>,
    main: Option<u32>,
    /// Articles in title order, from X/listing/titleOrdered/v1 (newer files have no title
    /// list in the header).
    listing: Option<Vec<u32>>,
    /// Articles and pictures are in namespace C (newer files) or A and I (older).
    pub content_ns: u8,
    /// Recently read file blocks and unpacked clusters.
    blocks: Vec<(u64, Vec<u8>)>,
    unpacked: Vec<(u32, Vec<u8>)>,
}

fn u16_at(b: &[u8], p: usize) -> u16 {
    u16::from_le_bytes([b[p], b[p + 1]])
}
fn u32_at(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]])
}
fn u64_at(b: &[u8], p: usize) -> u64 {
    u64::from_le_bytes(b[p..p + 8].try_into().unwrap())
}

/// zstd: a whole frame (or several) in memory.
fn unzstd(data: &[u8]) -> Option<Vec<u8>> {
    use ruzstd::io::Read;
    let mut src = data;
    let mut dec = ruzstd::decoding::StreamingDecoder::new(&mut src).ok()?;
    let mut out = Vec::new();
    dec.read_to_end(&mut out).ok()?;
    Some(out)
}

impl Zim {
    pub fn open(rd: &mut dyn At) -> Result<Zim, &'static str> {
        let h = rd.at(0, 80).ok_or("can't be read")?;
        if h.len() < 80 || u32_at(&h, 0) != 0x044D_495A {
            return Err("isn't a ZIM file");
        }
        let major = u16_at(&h, 4);
        let minor = u16_at(&h, 6);
        let title_ptr = u64_at(&h, 40);
        let main = u32_at(&h, 64);
        let mut z = Zim {
            entries: u32_at(&h, 24),
            clusters: u32_at(&h, 28),
            url_ptr: u64_at(&h, 32),
            title_ptr: if title_ptr == u64::MAX || title_ptr == 0 { None } else { Some(title_ptr) },
            cluster_ptr: u64_at(&h, 48),
            end: u64_at(&h, 72),
            mimes: Vec::new(),
            main: if main == u32::MAX { None } else { Some(main) },
            listing: None,
            content_ns: if major >= 6 && minor >= 1 { b'C' } else { b'A' },
            blocks: Vec::new(),
            unpacked: Vec::new(),
        };
        // The MIME types, a list of strings ending with an empty one.
        let m = z.read(rd, u64_at(&h, 56), 2048).ok_or("can't be read")?;
        for s in m.split(|b| *b == 0) {
            if s.is_empty() {
                break;
            }
            z.mimes.push(String::from_utf8_lossy(s).into_owned());
        }
        if z.title_ptr.is_none() {
            if let Some(i) = z.find(rd, b'X', "listing/titleOrdered/v1") {
                if let Some((_, b)) = z.content(rd, i) {
                    z.listing = Some(b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect());
                }
            }
        }
        kprintln!("zim: version {}.{}, {} entries, {} clusters, {} by title", major, minor, z.entries, z.clusters, z.listing.as_ref().map(|l| l.len()).unwrap_or(z.entries as usize));
        Ok(z)
    }

    /// `len` bytes from `off` (fewer at the end of the file), through a small block cache.
    fn read(&mut self, rd: &mut dyn At, off: u64, len: usize) -> Option<Vec<u8>> {
        if len > 64 * 1024 {
            return rd.at(off, len);
        }
        let mut out = Vec::with_capacity(len);
        let mut at = off;
        while out.len() < len {
            let blk = at / BLOCK;
            let k = match self.blocks.iter().position(|(b, _)| *b == blk) {
                Some(k) => k,
                None => {
                    let d = rd.at(blk * BLOCK, BLOCK as usize)?;
                    if self.blocks.len() >= 64 {
                        self.blocks.remove(0);
                    }
                    self.blocks.push((blk, d));
                    self.blocks.len() - 1
                }
            };
            let d = &self.blocks[k].1;
            let s = (at - blk * BLOCK) as usize;
            if s >= d.len() {
                break; // the end of the file
            }
            let n = (d.len() - s).min(len - out.len());
            out.extend_from_slice(&d[s..s + n]);
            at += n as u64;
        }
        Some(out)
    }

    /// Entry `i` (in path order).
    pub fn entry(&mut self, rd: &mut dyn At, i: u32) -> Option<Entry> {
        if i >= self.entries {
            return None;
        }
        let p = self.read(rd, self.url_ptr + i as u64 * 8, 8)?;
        let off = u64_at(&p, 0);
        let d = self.read(rd, off, 1024)?;
        if d.len() < 12 {
            return None;
        }
        let mime = u16_at(&d, 0);
        let ns = d[3];
        let (kind, strings) = match mime {
            0xFFFF => (Kind::Redirect(u32_at(&d, 8)), 12),
            0xFFFE | 0xFFFD => (Kind::Other, 8),
            _ => {
                if d.len() < 16 {
                    return None;
                }
                (Kind::Blob { mime, cluster: u32_at(&d, 8), blob: u32_at(&d, 12) }, 16)
            }
        };
        let rest = d.get(strings..)?;
        let mut parts = rest.splitn(3, |b| *b == 0);
        let url = String::from_utf8_lossy(parts.next()?).into_owned();
        let title = String::from_utf8_lossy(parts.next().unwrap_or(&[])).into_owned();
        Some(Entry { ns, url, title, kind })
    }

    pub fn mime(&self, m: u16) -> &str {
        self.mimes.get(m as usize).map(|s| s.as_str()).unwrap_or("")
    }

    /// The entry at a path, by binary search.
    pub fn find(&mut self, rd: &mut dyn At, ns: u8, url: &str) -> Option<u32> {
        let (mut lo, mut hi) = (0u32, self.entries);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let e = self.entry(rd, mid)?;
            match (e.ns, e.url.as_bytes()).cmp(&(ns, url.as_bytes())) {
                core::cmp::Ordering::Less => lo = mid + 1,
                core::cmp::Ordering::Greater => hi = mid,
                core::cmp::Ordering::Equal => return Some(mid),
            }
        }
        None
    }

    /// Follow redirects to the entry with the content.
    pub fn resolve(&mut self, rd: &mut dyn At, mut i: u32) -> Option<(u32, Entry)> {
        for _ in 0..8 {
            let e = self.entry(rd, i)?;
            match e.kind {
                Kind::Redirect(t) => i = t,
                _ => return Some((i, e)),
            }
        }
        None
    }

    /// An entry's content and MIME type (after redirects).
    pub fn content(&mut self, rd: &mut dyn At, i: u32) -> Option<(String, Vec<u8>)> {
        let (_, e) = self.resolve(rd, i)?;
        let Kind::Blob { mime, cluster, blob } = e.kind else { return None };
        let m = String::from(self.mime(mime));
        Some((m, self.blob(rd, cluster, blob)?))
    }

    fn cluster_range(&mut self, rd: &mut dyn At, c: u32) -> Option<(u64, u64)> {
        if c >= self.clusters {
            return None;
        }
        let p = self.read(rd, self.cluster_ptr + c as u64 * 8, 16)?;
        let start = u64_at(&p, 0);
        let end = if c + 1 < self.clusters && p.len() >= 16 { u64_at(&p, 8) } else { self.end };
        if end <= start {
            return None;
        }
        Some((start, end))
    }

    fn blob(&mut self, rd: &mut dyn At, c: u32, b: u32) -> Option<Vec<u8>> {
        let (start, end) = self.cluster_range(rd, c)?;
        let info = self.read(rd, start, 1)?;
        let comp = *info.first()?;
        let wide = comp & 0x10 != 0;
        let w = if wide { 8 } else { 4 };
        let off_at = |d: &[u8], k: usize| -> Option<u64> {
            let s = d.get(k * w..k * w + w)?;
            Some(if wide { u64_at(s, 0) } else { u32_at(s, 0) as u64 })
        };
        if comp & 15 <= 1 {
            // Stored as is: read just this blob.
            let first = self.read(rd, start + 1, w)?;
            let n = (off_at(&first, 0)? / w as u64) as usize;
            if b as usize + 1 >= n {
                return None;
            }
            let o = self.read(rd, start + 1 + b as u64 * w as u64, 2 * w)?;
            let (a, z) = (off_at(&o, 0)?, off_at(&o, 1)?);
            if z < a || start + 1 + z > end {
                return None;
            }
            return rd.at(start + 1 + a, (z - a) as usize);
        }
        if !self.unpacked.iter().any(|(k, _)| *k == c) {
            let raw = rd.at(start + 1, (end - start - 1) as usize)?;
            let data = match comp & 15 {
                4 => crate::xz::decompress(&raw, raw.len() * 4)?,
                5 => unzstd(&raw)?,
                _ => return None,
            };
            if self.unpacked.len() >= 3 {
                self.unpacked.remove(0);
            }
            self.unpacked.push((c, data));
        }
        let d = &self.unpacked.iter().find(|(k, _)| *k == c)?.1;
        let n = (off_at(d, 0)? / w as u64) as usize;
        if b as usize + 1 >= n {
            return None;
        }
        let (a, z) = (off_at(d, b as usize)? as usize, off_at(d, b as usize + 1)? as usize);
        d.get(a..z).map(|s| s.to_vec())
    }

    /// The first page to show.
    pub fn main_page(&mut self, rd: &mut dyn At) -> Option<u32> {
        let i = match self.main {
            Some(i) => i,
            None => self.find(rd, b'W', "mainPage")?,
        };
        self.resolve(rd, i).map(|(i, _)| i)
    }

    /// An article picked at random (for "Surprise me"), from `seed`: entries are tried until
    /// one is an article (in the content namespace, HTML, not the first page).
    pub fn random_article(&mut self, rd: &mut dyn At, seed: u64) -> Option<u32> {
        if self.entries == 0 {
            return None;
        }
        let main = self.main_page(rd);
        let mut x = seed | 1;
        for _ in 0..64 {
            // xorshift
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let i = (x % self.entries as u64) as u32;
            let Some((i, e)) = self.resolve(rd, i) else { continue };
            if e.ns != self.content_ns || Some(i) == main {
                continue;
            }
            if let Kind::Blob { mime, .. } = e.kind {
                if self.mime(mime).starts_with("text/html") {
                    return Some(i);
                }
            }
        }
        None
    }

    /// Metadata, such as "Title", "Description", "Language", "Date".
    pub fn meta(&mut self, rd: &mut dyn At, name: &str) -> Option<String> {
        let i = self.find(rd, b'M', name)?;
        let (_, d) = self.content(rd, i)?;
        Some(String::from_utf8_lossy(&d).into_owned())
    }

    fn by_title_count(&self) -> u32 {
        match &self.listing {
            Some(l) => l.len() as u32,
            None => self.entries,
        }
    }

    /// The k-th entry in title order.
    fn by_title(&mut self, rd: &mut dyn At, k: u32) -> Option<u32> {
        match &self.listing {
            Some(l) => l.get(k as usize).copied(),
            None => {
                let p = self.read(rd, self.title_ptr? + k as u64 * 4, 4)?;
                Some(u32_at(&p, 0))
            }
        }
    }

    /// Articles whose titles start with `prefix` (exactly as typed, then with capitals as
    /// titles usually have them): (entry, title), at most `max`.
    pub fn search(&mut self, rd: &mut dyn At, prefix: &str, max: usize) -> Vec<(u32, String)> {
        let mut out: Vec<(u32, String)> = Vec::new();
        let p = prefix.trim();
        if p.is_empty() {
            return out;
        }
        let mut first_cap = String::new();
        let mut c = p.chars();
        if let Some(f) = c.next() {
            first_cap.extend(f.to_uppercase());
            first_cap.push_str(c.as_str());
        }
        let words: String = p.split(' ').map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().chain(c).collect::<String>(),
                None => String::new(),
            }
        }).collect::<Vec<_>>().join(" ");
        let lower = p.to_lowercase();
        let mut tries: Vec<String> = Vec::new();
        for t in [first_cap, words, String::from(p), lower] {
            if !tries.contains(&t) {
                tries.push(t);
            }
        }
        let ns = self.content_ns;
        for t in tries {
            // The first title at or after the prefix.
            let (mut lo, mut hi) = (0u32, self.by_title_count());
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let Some(e) = self.by_title(rd, mid).and_then(|i| self.entry(rd, i)) else { return out };
                let key = if e.title.is_empty() { e.url.clone() } else { e.title.clone() };
                if (e.ns, key.as_bytes()) < (ns, t.as_bytes()) {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            let t_lower = t.to_lowercase();
            let mut k = lo;
            let mut looked = 0;
            while out.len() < max && k < self.by_title_count() && looked < 200 {
                looked += 1;
                let Some(i) = self.by_title(rd, k) else { break };
                k += 1;
                let Some(e) = self.entry(rd, i) else { break };
                let name = e.name();
                if e.ns != ns || !name.starts_with(t.as_str()) && !name.replace(' ', "_").starts_with(t.as_str()) {
                    break;
                }
                // Articles only (not pictures or redirects to the same article twice).
                let target = match e.kind {
                    Kind::Redirect(_) => self.resolve(rd, i).map(|(j, t)| {
                        // The article's own title when it matches too ("Eiffel Tower", not
                        // the misspelling "Eiffel Tour" that leads to it).
                        let tn = t.name();
                        let shown = if tn.to_lowercase().starts_with(&t_lower) || tn.eq_ignore_ascii_case(&name) {
                            tn
                        } else {
                            // Where it leads: "Beethoven  »  Ludwig van Beethoven".
                            alloc::format!("{}  \u{bb}  {}", name, tn)
                        };
                        (j, shown)
                    }),
                    Kind::Blob { mime, .. } if self.mime(mime).starts_with("text/html") => Some((i, name.clone())),
                    _ => None,
                };
                if let Some((j, n)) = target {
                    if !out.iter().any(|(o, n2)| *o == j || *n2 == n) {
                        out.push((j, n));
                    }
                }
            }
        }
        out
    }
}
