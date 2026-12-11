//! Copying an audio CD into Music: each track read from the disc, packed losslessly as FLAC
//! (about half the size of the CD's own sound, every sample the same) and saved in Theos
//! storage under Music/<album>/ with its title, artist, album and track number. A few
//! seconds of sound per step, so the screen keeps up.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::fs::DirEntry;
use crate::library::Storage;
use crate::usb::Usb;
use crate::video::flac;

/// Sound read per step: 4 seconds of CD audio.
const STEP: usize = 4 * 44_100 * 4;

struct Tags {
    title: String,
    artist: String,
    album: String,
    number: String,
}

/// The tags in a track's WAV header (the LIST/INFO chunk `fs/audiocd.rs` writes) and where
/// the sound starts.
fn read_header(h: &[u8]) -> Option<(Tags, usize)> {
    if h.get(..4)? != b"RIFF" || h.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut tags = Tags { title: String::new(), artist: String::new(), album: String::new(), number: String::new() };
    let mut p = 12;
    while p + 8 <= h.len() {
        let id = &h[p..p + 4];
        let len = u32::from_le_bytes([h[p + 4], h[p + 5], h[p + 6], h[p + 7]]) as usize;
        if id == b"data" {
            return Some((tags, p + 8));
        }
        if id == b"LIST" && h.get(p + 8..p + 12) == Some(b"INFO") {
            let mut q = p + 12;
            while q + 8 <= (p + 8 + len).min(h.len()) {
                let sid = &h[q..q + 4];
                let sl = u32::from_le_bytes([h[q + 4], h[q + 5], h[q + 6], h[q + 7]]) as usize;
                let text = h.get(q + 8..q + 8 + sl).map(|t| String::from(String::from_utf8_lossy(t).trim_end_matches('\0'))).unwrap_or_default();
                match sid {
                    b"INAM" => tags.title = text,
                    b"IART" => tags.artist = text,
                    b"IPRD" => tags.album = text,
                    b"ITRK" => tags.number = text,
                    _ => {}
                }
                q += 8 + sl + sl % 2;
            }
        }
        p += 8 + len + len % 2;
    }
    None
}

pub struct CdCopy {
    drive: u32,
    vol: usize,
    tracks: Vec<DirEntry>,
    /// The track being copied, where its sound starts, and how far it's got.
    k: usize,
    start: u64,
    at: u64,
    tags: Option<Tags>,
    enc: flac::Encoder,
    frames: Vec<u8>,
    carry: Vec<i16>,
    dir: Option<DirEntry>,
    pub folder: String,
    pub copied: usize,
    pub problem: Option<String>,
}

impl CdCopy {
    pub fn new(drive: u32, vol: usize, usb: &mut Usb) -> Option<CdCopy> {
        let root = usb.source_root(drive, vol)?;
        let tracks: Vec<DirEntry> = usb.list(drive, vol, &root).ok()?.into_iter().filter(|e| e.name.ends_with(".wav")).collect();
        if tracks.is_empty() {
            return None;
        }
        Some(CdCopy {
            drive,
            vol,
            tracks,
            k: 0,
            start: 0,
            at: 0,
            tags: None,
            enc: flac::Encoder::new(44_100),
            frames: Vec::new(),
            carry: Vec::new(),
            dir: None,
            folder: String::new(),
            copied: 0,
            problem: None,
        })
    }

    pub fn total(&self) -> usize {
        self.tracks.len()
    }
    /// The track being copied (1-based) and how far through it (per cent).
    pub fn progress(&self) -> (usize, u32) {
        let t = self.tracks.get(self.k);
        let pc = t.map(|t| ((self.at.saturating_sub(self.start)) * 100 / t.size.saturating_sub(self.start).max(1)) as u32).unwrap_or(100);
        (self.k + 1, pc.min(100))
    }
    pub fn done(&self) -> bool {
        self.k >= self.tracks.len() || self.problem.is_some()
    }

    /// The album's folder in Music (made when the first track is ready).
    fn folder_for(&mut self, storage: &mut Storage, usb: &mut Usb, album: &str) -> Result<DirEntry, crate::fs::FsError> {
        if let Some(d) = &self.dir {
            return Ok(d.clone());
        }
        let root = storage.root(usb)?;
        let list = storage.list(usb, &root)?;
        let music = match list.into_iter().find(|e| e.is_dir && e.name.eq_ignore_ascii_case("Music")) {
            Some(d) => d,
            None => storage.mkdir_in(usb, &root, "Music")?,
        };
        let name = if album.is_empty() || album == "Audio CD" {
            let (y, m, d) = crate::rtc::date();
            format!("Audio CD {}-{:02}-{:02}", y, m, d)
        } else {
            album.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '-' } else { c }).collect()
        };
        let existing = storage.list(usb, &music)?;
        let dir = match existing.into_iter().find(|e| e.is_dir && e.name.eq_ignore_ascii_case(&name)) {
            Some(d) => d,
            None => storage.mkdir_in(usb, &music, &name)?,
        };
        self.folder = format!("Music/{}", name);
        self.dir = Some(dir.clone());
        Ok(dir)
    }

    /// Copy a little more. True when something changed on screen.
    pub fn step(&mut self, storage: &mut Storage, usb: &mut Usb) -> bool {
        if self.done() {
            return false;
        }
        let t = self.tracks[self.k].clone();
        if self.tags.is_none() {
            let h = usb.drive_read_part(self.drive, self.vol, &t, 0, 4096).unwrap_or_default();
            match read_header(&h) {
                Some((tags, start)) => {
                    self.start = start as u64;
                    self.at = start as u64;
                    self.tags = Some(tags);
                    self.enc = flac::Encoder::new(44_100);
                    self.frames.clear();
                    self.carry.clear();
                }
                None => {
                    self.problem = Some(String::from("The CD couldn't be read"));
                    return true;
                }
            }
        }
        if self.at < t.size {
            let want = STEP.min((t.size - self.at) as usize);
            let Ok(data) = usb.drive_read_part(self.drive, self.vol, &t, self.at, want) else {
                self.problem = Some(format!("Track {} couldn't be read (is the disc scratched?)", self.k + 1));
                return true;
            };
            if data.is_empty() {
                self.problem = Some(String::from("The CD couldn't be read"));
                return true;
            }
            self.at += data.len() as u64;
            self.carry.extend(data.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])));
            let block = flac::BLOCK * 2;
            let last = self.at >= t.size;
            let whole = if last { self.carry.len() } else { self.carry.len() / block * block };
            let pcm: Vec<i16> = self.carry.drain(..whole).collect();
            for b in pcm.chunks(block) {
                self.frames.extend_from_slice(&self.enc.frame(b));
            }
            if !last {
                return true;
            }
        }
        // The track is all read: save it.
        let tags = self.tags.take().unwrap();
        let file = self.flac_file(&tags);
        let r = (|| -> Result<String, crate::fs::FsError> {
            let dir = self.folder_for(storage, usb, &tags.album)?;
            let names = storage.names_in(usb, &dir)?;
            let n: u32 = tags.number.parse().unwrap_or(self.k as u32 + 1);
            let safe: String = tags.title.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '-' } else { c }).collect();
            let want = format!("{:02} {}.flac", n, safe.trim());
            let name = crate::library::unique_name(&names, &want, file.len() as u64).unwrap_or(want);
            storage.save_file(usb, &dir, None, &name, &file)?;
            Ok(name)
        })();
        match r {
            Ok(name) => {
                kprintln!("cdcopy: saved {}/{} ({} bytes)", self.folder, name, file.len());
                self.copied += 1;
            }
            Err(e) => self.problem = Some(format!("Couldn't save: {}", e.message())),
        }
        self.frames = Vec::new();
        self.k += 1;
        true
    }

    fn flac_file(&self, t: &Tags) -> Vec<u8> {
        let mut vc = Vec::new();
        let vendor = b"Theos";
        vc.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        vc.extend_from_slice(vendor);
        let mut comments = Vec::new();
        for (k, v) in [("TITLE", &t.title), ("ARTIST", &t.artist), ("ALBUM", &t.album), ("TRACKNUMBER", &t.number)] {
            if !v.is_empty() && !(k == "ALBUM" && v == "Audio CD") {
                comments.push(format!("{}={}", k, v));
            }
        }
        vc.extend_from_slice(&(comments.len() as u32).to_le_bytes());
        for c in &comments {
            vc.extend_from_slice(&(c.len() as u32).to_le_bytes());
            vc.extend_from_slice(c.as_bytes());
        }
        let mut out = Vec::with_capacity(self.frames.len() + 256);
        out.extend_from_slice(b"fLaC");
        out.extend_from_slice(&[0x00, 0, 0, 34]);
        out.extend_from_slice(&self.enc.streaminfo());
        let n = vc.len() as u32;
        out.extend_from_slice(&[0x84, (n >> 16) as u8, (n >> 8) as u8, n as u8]);
        out.extend_from_slice(&vc);
        out.extend_from_slice(&self.frames);
        out
    }
}
