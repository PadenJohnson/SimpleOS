//! An audio CD as a folder of WAV files, one per track ("01 Track 1.wav"), so Music can play
//! it and copy it like any other songs. The sound is read from the disc as it's needed (raw
//! CD audio: 44.1 kHz, 16-bit stereo, 2352 bytes a sector); each file starts with a WAV
//! header naming the track, the album and the artist when the disc has CD-Text.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::{BlockDev, DirEntry, FsError};

pub const RAW: usize = 2352;

#[derive(Clone)]
pub struct Track {
    pub number: u8,
    pub start: u32,
    pub sectors: u32,
}

pub struct AudioCd {
    pub tracks: Vec<Track>,
    pub album: String,
    pub artist: String,
    /// Track titles from CD-Text (empty if the disc has none), by track number.
    pub titles: Vec<(u8, String, String)>,
}

/// A RIFF INFO entry, padded to an even length.
fn info(out: &mut Vec<u8>, id: &[u8; 4], text: &str) {
    if text.is_empty() {
        return;
    }
    let mut t = Vec::from(text.as_bytes());
    t.push(0);
    out.extend_from_slice(id);
    out.extend_from_slice(&(t.len() as u32).to_le_bytes());
    let pad = t.len() % 2;
    out.extend_from_slice(&t);
    if pad == 1 {
        out.push(0);
    }
}

impl AudioCd {
    fn title(&self, t: &Track) -> (String, String) {
        match self.titles.iter().find(|(n, _, _)| *n == t.number) {
            Some((_, title, who)) if !title.is_empty() => (title.clone(), if who.is_empty() { self.artist.clone() } else { who.clone() }),
            _ => (format!("Track {}", t.number), self.artist.clone()),
        }
    }

    /// The WAV header for a track: RIFF, fmt, LIST/INFO (title, artist, album, number), data.
    fn header(&self, t: &Track) -> Vec<u8> {
        let (title, artist) = self.title(t);
        let mut list = Vec::new();
        list.extend_from_slice(b"INFO");
        info(&mut list, b"INAM", &title);
        info(&mut list, b"IART", &artist);
        info(&mut list, b"IPRD", &self.album);
        info(&mut list, b"ITRK", &format!("{}", t.number));
        let data = t.sectors as u64 * RAW as u64;
        let mut h = Vec::with_capacity(64 + list.len());
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&((4 + 24 + 8 + list.len() as u64 + 8 + data) as u32).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes()); // PCM
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&44100u32.to_le_bytes());
        h.extend_from_slice(&(44100u32 * 4).to_le_bytes());
        h.extend_from_slice(&4u16.to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"LIST");
        h.extend_from_slice(&(list.len() as u32).to_le_bytes());
        h.extend_from_slice(&list);
        h.extend_from_slice(b"data");
        h.extend_from_slice(&(data as u32).to_le_bytes());
        h
    }

    pub fn list(&self) -> Vec<DirEntry> {
        self.tracks
            .iter()
            .map(|t| {
                let (title, _) = self.title(t);
                let clean: String = title.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '-' } else { c }).collect();
                DirEntry {
                    name: format!("{:02} {}.wav", t.number, clean),
                    is_dir: false,
                    size: self.header(t).len() as u64 + t.sectors as u64 * RAW as u64,
                    first_cluster: t.start,
                    contiguous: true,
                    loc: Vec::new(),
                    mtime: 0,
                }
            })
            .collect()
    }

    pub fn read_part(&self, dev: &mut dyn BlockDev, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let t = self.tracks.iter().find(|t| t.start == file.first_cluster).ok_or(FsError::Io)?;
        let h = self.header(t);
        let end = (offset + len as u64).min(file.size);
        let mut out = Vec::with_capacity(end.saturating_sub(offset) as usize);
        let mut at = offset;
        if at < h.len() as u64 {
            let e = (end as usize).min(h.len());
            out.extend_from_slice(&h[at as usize..e]);
            at = e as u64;
        }
        // The sound: whole sectors from the disc, as many at a time as fit in 64 KiB.
        while at < end {
            let pcm = at - h.len() as u64;
            let sector = (pcm / RAW as u64) as u32;
            let skip = (pcm % RAW as u64) as usize;
            let want = (end - at) as usize;
            let n = (skip + want).div_ceil(RAW).min(27).min((t.sectors - sector) as usize);
            if n == 0 {
                break;
            }
            let mut buf = vec![0u8; n * RAW];
            dev.read_audio((t.start + sector) as u64, n, &mut buf)?;
            let take = (n * RAW - skip).min(want);
            out.extend_from_slice(&buf[skip..skip + take]);
            at += take as u64;
        }
        Ok(out)
    }
}

/// CD-Text (from READ TOC format 5): album and track titles and performers.
pub fn parse_cd_text(d: &[u8]) -> (String, String, Vec<(u8, String, String)>) {
    // Pack type 0x80 = titles, 0x81 = performers; the text of track after track runs on,
    // each ending with a zero byte, starting at the pack's track number. Block 0 only.
    let mut texts: [(Option<u8>, Vec<u8>); 2] = [(None, Vec::new()), (None, Vec::new())];
    for p in d.get(4..).unwrap_or(&[]).chunks_exact(18) {
        let kind = match p[0] {
            0x80 => 0,
            0x81 => 1,
            _ => continue,
        };
        if (p[3] >> 4) & 7 != 0 || p[3] & 0x80 != 0 {
            continue; // another language, or two-byte characters
        }
        if texts[kind].0.is_none() {
            texts[kind].0 = Some(p[1] & 0x7F);
        }
        texts[kind].1.extend_from_slice(&p[4..16]);
    }
    let split = |(first, bytes): &(Option<u8>, Vec<u8>)| -> Vec<(u8, String)> {
        let mut out: Vec<(u8, String)> = Vec::new();
        let mut n = first.unwrap_or(0);
        for s in bytes.split(|b| *b == 0) {
            let t: String = s.iter().map(|&b| b as char).collect(); // ISO 8859-1
            // A tab means "the same as before".
            let t = if t == "\t" { out.last().map(|l| l.1.clone()).unwrap_or_default() } else { t };
            out.push((n, String::from(t.trim())));
            n = n.saturating_add(1);
        }
        out
    };
    let titles = split(&texts[0]);
    let people = split(&texts[1]);
    let album = titles.iter().find(|(n, _)| *n == 0).map(|t| t.1.clone()).unwrap_or_default();
    let artist = people.iter().find(|(n, _)| *n == 0).map(|t| t.1.clone()).unwrap_or_default();
    let tracks = titles
        .iter()
        .filter(|(n, t)| *n > 0 && !t.is_empty())
        .map(|(n, t)| (*n, t.clone(), people.iter().find(|(m, _)| m == n).map(|p| p.1.clone()).unwrap_or_default()))
        .collect();
    (album, artist, tracks)
}
