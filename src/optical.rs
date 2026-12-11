//! CD and DVD drives, inside the PC (SATA or IDE: SCSI commands in ATAPI packets) or on USB
//! (the same commands through USB mass storage, `msc.rs`). A drive
//! is checked every second or so for a disc; when one goes in, its contents show up like a
//! USB drive's (see `usb.rs`): data discs (ISO 9660 / Joliet, DVD-Video) as folders and files,
//! audio CDs as one WAV file per track (`fs/audiocd.rs`). Read only. DVDs with CSS copy
//! protection (most films sold on DVD) are recognised but can't be played.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use spin::Mutex;

use crate::ahci::AhciPort;
use crate::fs::audiocd::{self, AudioCd, Track};
use crate::fs::{self, BlockDev, FsError, Volume};
use crate::hc::Hc;
use crate::ide::IdeAtapi;
use crate::msc::{IoError, MassStorage};

pub enum Link {
    Ahci(AhciPort),
    Ide(IdeAtapi),
    /// A USB drive: its controller (an index into the USB controllers) and the drive.
    Usb { ctrl: usize, ms: MassStorage },
    /// A USB drive that was unplugged (its place is used again by the next one).
    Gone,
    /// Boot option "testcd": a pretend drive with an audio CD in it (QEMU can't emulate one).
    Test,
}

static FOUND: Mutex<Vec<Optical>> = Mutex::new(Vec::new());

/// A drive found while looking for disks (`ahci.rs`, `ide.rs`).
pub fn found(l: Link) {
    FOUND.lock().push(Optical::new(l));
}

/// The drives found so far (taken once, by `usb.rs`).
pub fn take() -> Vec<Optical> {
    core::mem::take(&mut *FOUND.lock())
}

pub struct Optical {
    pub name: String,
    link: Link,
    pub has_disc: bool,
    pub blocks: u64,
    /// A DVD with CSS copy protection.
    pub protected: bool,
    pub next_check: u64,
}

fn be32(b: &[u8], p: usize) -> u32 {
    u32::from_be_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]])
}

impl Optical {
    fn new(link: Link) -> Optical {
        let model = match &link {
            Link::Ahci(p) => p.model.clone(),
            Link::Ide(a) => a.model.clone(),
            Link::Usb { ms, .. } => alloc::format!("{} {}", ms.vendor, ms.product).trim().into(),
            Link::Gone => String::new(),
            Link::Test => String::from("Test CD drive"),
        };
        let name = if model.is_empty() { String::from("CD/DVD drive") } else { model };
        Optical { name, link, has_disc: false, blocks: 0, protected: false, next_check: 0 }
    }

    /// A USB drive on controller `ctrl`.
    pub fn usb(ctrl: usize, ms: MassStorage) -> Optical {
        Optical::new(Link::Usb { ctrl, ms })
    }

    /// Whether this is a USB drive in one of these slots of controller `ci`.
    pub fn on_usb(&self, ci: usize, slots: &[u8]) -> bool {
        matches!(&self.link, Link::Usb { ctrl, ms } if *ctrl == ci && slots.contains(&ms.slot))
    }

    pub fn is_gone(&self) -> bool {
        matches!(self.link, Link::Gone)
    }

    /// The USB drive was unplugged.
    pub fn unplugged(&mut self) {
        self.link = Link::Gone;
        self.has_disc = false;
        self.next_check = u64::MAX;
    }

    /// One command; up to `len` bytes back. `hcs`: the USB controllers (for a USB drive).
    fn cmd(&mut self, hcs: &mut [Hc], cdb: [u8; 12], len: usize, ms: u64) -> Result<Vec<u8>, u32> {
        match &mut self.link {
            Link::Ahci(p) => p.packet(&cdb, len, ms).map(|d| d.to_vec()),
            Link::Ide(a) => {
                let mut v = vec![0u8; len];
                a.packet(&cdb, &mut v, ms)?;
                Ok(v)
            }
            Link::Usb { ctrl, ms: m } => {
                let hc = hcs.get_mut(*ctrl).ok_or(0x100u32)?;
                m.packet(hc, &cdb, len, ms).map_err(|e| match e {
                    IoError::CommandFailed => 0x51,
                    IoError::NotReady => 0x52,
                    IoError::Protocol => 0x53,
                    IoError::Usb(_) => 0x100,
                })
            }
            Link::Gone => Err(0x100),
            Link::Test => test_disc(&cdb, len),
        }
    }

    /// Is a disc in and ready? (A "not ready" answer is cleared by asking why.)
    pub fn ready(&mut self, hcs: &mut [Hc]) -> bool {
        if self.cmd(hcs, [0; 12], 0, 2000).is_ok() {
            return true;
        }
        let mut sense = [0u8; 12];
        sense[0] = 0x03; // REQUEST SENSE
        sense[4] = 18;
        let _ = self.cmd(hcs, sense, 18, 2000);
        false
    }

    fn capacity(&mut self, hcs: &mut [Hc]) -> Option<u64> {
        let mut c = [0u8; 12];
        c[0] = 0x25; // READ CAPACITY
        let d = self.cmd(hcs, c, 8, 10_000).ok()?;
        Some(be32(&d, 0) as u64 + 1)
    }

    /// The table of contents: (track number, control bits, start), ending with the lead-out
    /// (track 0xAA).
    fn toc(&mut self, hcs: &mut [Hc]) -> Vec<(u8, u8, u32)> {
        let mut c = [0u8; 12];
        c[0] = 0x43; // READ TOC, format 0, addresses as LBA
        c[6] = 1;
        c[7] = (804 >> 8) as u8;
        c[8] = 804u16 as u8;
        let Ok(d) = self.cmd(hcs, c, 804, 10_000) else { return Vec::new() };
        let len = (u16::from_be_bytes([d[0], d[1]]) as usize + 2).min(d.len());
        d[4..len].chunks_exact(8).map(|e| (e[2], e[1] & 0x0F, be32(e, 4))).collect()
    }

    fn cd_text(&mut self, hcs: &mut [Hc]) -> Option<Vec<u8>> {
        let mut c = [0u8; 12];
        c[0] = 0x43;
        c[2] = 5; // CD-Text
        c[7] = 0x10;
        c[8] = 0x00;
        let d = self.cmd(hcs, c, 0x1000, 10_000).ok()?;
        let len = (u16::from_be_bytes([d[0], d[1]]) as usize + 2).min(d.len());
        (len > 4).then(|| d[..len].to_vec())
    }

    /// Whether a DVD has CSS copy protection (READ DVD STRUCTURE, copyright information).
    fn css(&mut self, hcs: &mut [Hc]) -> bool {
        let mut c = [0u8; 12];
        c[0] = 0xAD;
        c[7] = 0x01;
        c[9] = 8;
        self.cmd(hcs, c, 8, 5000).is_ok_and(|d| d[4] == 1)
    }

    /// Open the tray.
    pub fn eject(&mut self, hcs: &mut [Hc]) {
        let mut c = [0u8; 12];
        c[0] = 0x1E; // allow removal
        let _ = self.cmd(hcs, c, 0, 2000);
        let mut c = [0u8; 12];
        c[0] = 0x1B; // START STOP UNIT: eject
        c[4] = 0x02;
        let _ = self.cmd(hcs, c, 0, 10_000);
    }

    /// A disc went in: what's on it.
    pub fn read_disc(&mut self, hcs: &mut [Hc]) -> Vec<Volume> {
        self.blocks = self.capacity(hcs).unwrap_or(0);
        let toc = self.toc(hcs);
        let mut vols = Vec::new();
        let audio: Vec<Track> = toc
            .windows(2)
            .filter(|w| w[0].1 & 4 == 0 && w[0].0 != 0xAA)
            .map(|w| {
                // A data session after the music starts 11,400 sectors after the last song.
                let gap = if w[1].1 & 4 != 0 && w[1].0 != 0xAA { 11_400 } else { 0 };
                Track { number: w[0].0, start: w[0].2, sectors: w[1].2.saturating_sub(w[0].2).saturating_sub(gap) }
            })
            .filter(|t| t.sectors > 0)
            .collect();
        if !audio.is_empty() {
            let (album, artist, titles) = self.cd_text(hcs).map(|d| audiocd::parse_cd_text(&d)).unwrap_or_default();
            kprintln!("optical: audio CD, {} tracks{}", audio.len(), if album.is_empty() { String::new() } else { alloc::format!(", \"{}\"", album) });
            vols.push(fs::audio_volume(AudioCd { tracks: audio, album, artist, titles }));
        }
        // Data: anything but a disc of music only.
        if toc.is_empty() || toc.iter().any(|t| t.1 & 4 != 0 && t.0 != 0xAA) {
            let blocks = self.blocks;
            self.protected = self.css(hcs);
            let mut data = fs::probe(&mut DiscIo { o: self, hcs }, blocks);
            if self.protected {
                kprintln!("optical: a DVD with CSS copy protection");
                data.iter_mut().for_each(|v| v.hide_dvd_titles());
            }
            vols.extend(data);
        }
        kprintln!("optical: {}: disc with {} volume(s), {} MB", self.name, vols.len(), self.blocks * 2048 >> 20);
        vols
    }
}

/// A drive with what it takes to send it commands, as a block device for the file systems.
pub struct DiscIo<'a> {
    pub o: &'a mut Optical,
    pub hcs: &'a mut [Hc],
}

impl BlockDev for DiscIo<'_> {
    fn block_size(&self) -> usize {
        2048
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), FsError> {
        self.o.read_blocks(self.hcs, lba, buf)
    }
    fn read_audio(&mut self, lba: u64, count: usize, buf: &mut [u8]) -> Result<(), FsError> {
        self.o.read_audio(self.hcs, lba, count, buf)
    }
}

impl Optical {
    fn read_blocks(&mut self, hcs: &mut [Hc], lba: u64, buf: &mut [u8]) -> Result<(), FsError> {
        let total = buf.len() / 2048;
        let mut done = 0;
        while done < total {
            let n = (total - done).min(32);
            let mut c = [0u8; 12];
            c[0] = 0xA8; // READ (12)
            c[2..6].copy_from_slice(&((lba + done as u64) as u32).to_be_bytes());
            c[6..10].copy_from_slice(&(n as u32).to_be_bytes());
            let d = self.cmd(hcs, c, n * 2048, 20_000).map_err(|e| {
                kprintln!("optical: read error {:#x} at block {}", e, lba + done as u64);
                FsError::Io
            })?;
            buf[done * 2048..(done + n) * 2048].copy_from_slice(&d[..n * 2048]);
            done += n;
        }
        Ok(())
    }
    fn read_audio(&mut self, hcs: &mut [Hc], lba: u64, count: usize, buf: &mut [u8]) -> Result<(), FsError> {
        let raw = audiocd::RAW;
        let mut done = 0;
        while done < count {
            let n = (count - done).min(27);
            let mut c = [0u8; 12];
            c[0] = 0xBE; // READ CD
            c[1] = 0x04; // CD audio sectors
            c[2..6].copy_from_slice(&((lba + done as u64) as u32).to_be_bytes());
            c[6] = (n >> 16) as u8;
            c[7] = (n >> 8) as u8;
            c[8] = n as u8;
            c[9] = 0x10; // the sound only
            let d = self.cmd(hcs, c, n * raw, 20_000).map_err(|e| {
                kprintln!("optical: audio read error {:#x} at sector {}", e, lba + done as u64);
                FsError::Io
            })?;
            buf[done * raw..(done + n) * raw].copy_from_slice(&d[..n * raw]);
            done += n;
        }
        Ok(())
    }
}

/// The pretend drive's answers: an audio CD of three short tracks (a chord on each, so they
/// can be told apart by ear) with CD-Text.
fn test_disc(cdb: &[u8; 12], len: usize) -> Result<Vec<u8>, u32> {
    const TRACKS: [(u32, u32); 3] = [(0, 600), (600, 750), (1350, 450)]; // 8, 10 and 6 seconds
    const END: u32 = 1800;
    let mut v = vec![0u8; len];
    match cdb[0] {
        0x00 | 0x1E | 0x1B => {}
        0x25 => v[..4].copy_from_slice(&(END - 1).to_be_bytes()),
        0x43 if cdb[2] == 0 => {
            let mut toc = vec![0u8, 0, 1, 3];
            for (n, (start, _)) in TRACKS.iter().enumerate() {
                toc.extend_from_slice(&[0, 0x10, n as u8 + 1, 0]);
                toc.extend_from_slice(&start.to_be_bytes());
            }
            toc.extend_from_slice(&[0, 0x10, 0xAA, 0]);
            toc.extend_from_slice(&END.to_be_bytes());
            let l = (toc.len() - 2) as u16;
            toc[..2].copy_from_slice(&l.to_be_bytes());
            v[..toc.len()].copy_from_slice(&toc);
        }
        0x43 if cdb[2] == 5 => {
            let mut out = vec![0u8; 4];
            for (kind, items) in [(0x80u8, ["Theos Test Tones", "Morning", "Noon", "Evening"]), (0x81, ["The Test Band", "", "", ""])] {
                let mut text = Vec::new();
                for s in items {
                    text.extend_from_slice(s.as_bytes());
                    text.push(0);
                }
                let mut pos = 0;
                for chunk in text.chunks(12) {
                    let track = text[..pos].iter().filter(|b| **b == 0).count() as u8;
                    out.extend_from_slice(&[kind, track, 0, 0]);
                    let mut c = chunk.to_vec();
                    c.resize(12, 0);
                    out.extend_from_slice(&c);
                    out.extend_from_slice(&[0, 0]);
                    pos += chunk.len();
                }
            }
            let l = (out.len() - 2) as u16;
            out[..2].copy_from_slice(&l.to_be_bytes());
            v[..out.len()].copy_from_slice(&out);
        }
        0xBE => {
            let lba = be32(cdb, 2);
            let n = (cdb[6] as usize) << 16 | (cdb[7] as usize) << 8 | cdb[8] as usize;
            // A major chord on each track, a fourth higher each time.
            for s in 0..n {
                let sector = lba + s as u32;
                let t = TRACKS.iter().rposition(|(start, _)| sector >= *start).unwrap_or(0);
                let root = [261.63f32, 349.23, 466.16][t];
                for i in 0..audiocd::RAW / 4 {
                    let k = (sector as usize * (audiocd::RAW / 4) + i) as f32 / 44_100.0;
                    let x = [1.0f32, 1.26, 1.5].iter().map(|m| libm::sinf(core::f32::consts::TAU * root * m * k)).sum::<f32>() / 3.0;
                    let smp = ((x * 9000.0) as i16).to_le_bytes();
                    let o = s * audiocd::RAW + i * 4;
                    v[o..o + 2].copy_from_slice(&smp);
                    v[o + 2..o + 4].copy_from_slice(&smp);
                }
            }
        }
        _ => return Err(0x51), // not a data disc
    }
    Ok(v)
}
