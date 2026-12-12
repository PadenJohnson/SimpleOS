//! The Family Pack that comes with Theos: public-domain photos, films, songs and picture books
//! (made by tools/make-family-pack.py) in the boot partition's "family" folder, laid out as
//! Theos storage is (Photos/Family Pack, Videos, Music/Family Songs, Books/Children's Books).
//! The first time Theos has storage, they're copied into it, in the background a piece at a
//! time, so they're the family's own from then on: in Photos, Videos, Music and Books, to keep,
//! move or delete, and taken along when Theos is installed on a computer.
//!
//! "Family Pack.txt" in Theos storage says it's been done, so what's deleted isn't copied
//! again. A copy that stopped part way (the stick pulled out, the computer turned off) goes on
//! at the next start, skipping what's already there; a file appears only once it's complete
//! (its name is added last), and nothing already in storage is replaced.

use alloc::collections::VecDeque;
use alloc::format;

use crate::fs::{DirEntry, FsError, Pending};
use crate::library::Storage;
use crate::usb::Usb;

/// The note in Theos storage that the pack has been copied.
pub const DONE_FILE: &str = "Family Pack.txt";
/// Bytes copied per step: small enough that the desktop stays smooth on a slow stick.
const PIECE: usize = 512 * 1024;

#[derive(PartialEq, Eq)]
enum State {
    /// Not looked yet (waiting for storage and for the desktop to settle).
    Unchecked,
    Copying,
    Done,
}

pub struct Family {
    state: State,
    /// (a file or folder in the boot partition's "family", the storage folder it goes in)
    queue: VecDeque<(DirEntry, DirEntry)>,
    /// A file being copied a piece at a time: (source, its space in storage, next offset).
    stream: Option<(DirEntry, Pending, u64)>,
    copied: usize,
    skipped: usize,
    bytes: u64,
}

pub enum Event {
    Started,
    Finished(usize),
}

impl Family {
    pub const fn new() -> Family {
        Family { state: State::Unchecked, queue: VecDeque::new(), stream: None, copied: 0, skipped: 0, bytes: 0 }
    }

    pub fn busy(&self) -> bool {
        self.state == State::Copying
    }

    /// One step (call when Theos storage is there).
    pub fn step(&mut self, storage: &mut Storage, usb: &mut Usb) -> Option<Event> {
        match self.state {
            State::Done => None,
            State::Unchecked => self.start(storage, usb),
            State::Copying => match self.copy_step(storage, usb) {
                Ok(e) => e,
                Err(e) => {
                    if let Some((src, p, _)) = self.stream.take() {
                        let _ = storage.abort_file(usb, p);
                        kprintln!("family: \"{}\" couldn't be copied", src.name);
                    }
                    self.state = State::Done;
                    if e == FsError::Full {
                        // (Not tried again at every start: storage would only fill up again.)
                        let _ = storage.write_root_file(usb, DONE_FILE, b"Theos storage was full while the Family Pack was being copied here; the rest wasn't copied.\r\n");
                        kprintln!("family: Theos storage is full; stopped after {} file(s)", self.copied);
                    } else {
                        kprintln!("family: stopped ({:?}) after {} file(s); goes on at the next start", e, self.copied);
                    }
                    None
                }
            },
        }
    }

    fn start(&mut self, storage: &mut Storage, usb: &mut Usb) -> Option<Event> {
        self.state = State::Done;
        if storage.root_entry(usb, DONE_FILE).is_some() {
            return None;
        }
        let list = crate::display::boot_folder(storage, usb, "family").ok()?;
        if list.is_empty() {
            return None;
        }
        let root = storage.root(usb).ok()?;
        for e in list {
            self.queue.push_back((e, root.clone()));
        }
        self.state = State::Copying;
        kprintln!("family: copying the Family Pack into Theos storage");
        Some(Event::Started)
    }

    fn copy_step(&mut self, storage: &mut Storage, usb: &mut Usb) -> Result<Option<Event>, FsError> {
        if let Some((src, p, off)) = self.stream.take() {
            let part = crate::display::boot_read_part(storage, usb, &src, off, PIECE.min((src.size - off) as usize)).filter(|b| !b.is_empty());
            let Some(part) = part else {
                self.stream = Some((src, p, off));
                return Err(FsError::Io);
            };
            if let Err(e) = storage.write_part(usb, &p, off, &part) {
                self.stream = Some((src, p, off));
                return Err(e);
            }
            let next = off + part.len() as u64;
            if next < src.size {
                self.stream = Some((src, p, next));
            } else {
                storage.finish_file(usb, p)?;
                self.copied += 1;
                self.bytes += src.size;
            }
            return Ok(None);
        }
        let Some((src, dst)) = self.queue.pop_front() else {
            let note = format!(
                "The Family Pack (photos, films, songs and picture books, all public domain) came with Theos and was copied into Theos storage: {} file(s). What's deleted isn't copied again.\r\n",
                self.copied + self.skipped
            );
            let _ = storage.write_root_file(usb, DONE_FILE, note.as_bytes());
            kprintln!("family: done ({} copied, {} already there, {} MB)", self.copied, self.skipped, self.bytes >> 20);
            self.state = State::Done;
            return Ok(Some(Event::Finished(self.copied)));
        };
        let existing = storage.list(usb, &dst)?.into_iter().find(|e| e.name.eq_ignore_ascii_case(&src.name));
        if src.is_dir {
            let dir = match existing {
                Some(e) if e.is_dir => e,
                // (A file of the folder's name: left alone, and the folder with it.)
                Some(_) => return Ok(None),
                None => storage.mkdir_in(usb, &dst, &src.name)?,
            };
            let children = crate::display::boot_list(storage, usb, &src).map_err(|_| FsError::Io)?;
            for c in children {
                self.queue.push_back((c, dir.clone()));
            }
            return Ok(None);
        }
        if existing.is_some() {
            self.skipped += 1;
            return Ok(None);
        }
        if src.size == 0 {
            storage.create_in(usb, &dst, &src.name, &[])?;
            self.copied += 1;
            return Ok(None);
        }
        let p = storage.begin_file(usb, &dst, &src.name, src.size)?;
        self.stream = Some((src, p, 0));
        Ok(None)
    }
}
