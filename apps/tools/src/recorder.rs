//! Voice Recorder: record from a microphone (a laptop's built-in one, a microphone or headset
//! plugged into the jack, or a USB one), with a level meter and the shape of the recording as
//! it grows; pause and carry on; play it back; keep it (a FLAC file in Music, in a
//! "Recordings" folder) or throw it away.
//!
//! The sound comes from hda.rs (`record_start`, `record_take`), which finds the inputs on the
//! sound card and USB microphones. Recordings are kept in memory as 48 kHz mono until kept, up
//! to 20 minutes.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::hda::{InputInfo, RATE};
// (Part of the tools program, which runs separately: the microphone through Theos, the
// sound-in right.)
use crate::interrupts::HZ;

const INK: u32 = rgb(28, 32, 40);
const DIM: u32 = rgb(110, 116, 126);
const ACCENT: u32 = rgb(52, 120, 220);
const RED: u32 = rgb(222, 56, 56);
/// The longest recording: 20 minutes.
const MAX_FRAMES: usize = RATE as usize * 60 * 20;
/// The recording's shape: one peak per 10 ms.
const PEAK_FRAMES: usize = RATE as usize / 100;

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    /// Nothing recorded yet (or thrown away / kept).
    Ready,
    Recording,
    Paused,
    /// A recording waiting to be kept or thrown away.
    Done,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Btn {
    Record,
    Pause,
    Resume,
    Stop,
    Play,
    Keep,
    Delete,
    Input,
}

pub enum RecorderAction {
    None,
    Redraw,
    /// Keep the recording: this file name and its bytes (FLAC).
    Save(String, Vec<u8>),
}

pub struct Recorder {
    state: State,
    /// The recording, 48 kHz mono, and its peaks (0..=32767) every 10 ms.
    pcm: Vec<i16>,
    peaks: Vec<u16>,
    /// How loud it is now (0..=32767), falling slowly.
    level: u32,
    /// The input chosen (an InputInfo key; AUTO first), and the one recording.
    choice: u32,
    from: String,
    inputs: Vec<InputInfo>,
    /// Playing back: where in the recording, and where the sound card is.
    play: Option<(usize, u64)>,
    message: Option<(String, u64)>,
    /// When recording started, and what had been recorded then (for pauses).
    pub busy: bool,
}

impl Recorder {
    pub fn new() -> Recorder {
        Recorder { state: State::Ready, pcm: Vec::new(), peaks: Vec::new(), level: 0, choice: crate::hda::AUTO, from: String::new(), inputs: Vec::new(), play: None, message: None, busy: false }
    }

    /// The window was opened: look at the inputs again.
    pub fn opened(&mut self) {
        self.inputs = crate::hda::inputs();
    }

    /// The window was closed: stop recording or playing (the recording stays until kept or
    /// thrown away).
    pub fn closed(&mut self) {
        if self.state == State::Recording {
            crate::hda::record_stop();
            self.state = if self.pcm.is_empty() { State::Ready } else { State::Done };
        }
        self.stop_play();
    }

    fn input_name(&self) -> String {
        if self.choice == crate::hda::AUTO {
            return String::from("Automatic");
        }
        self.inputs.iter().find(|i| i.key == self.choice).map(|i| i.name.clone()).unwrap_or_else(|| String::from("Automatic"))
    }

    fn seconds(&self) -> usize {
        self.pcm.len() / RATE as usize
    }

    fn start_recording(&mut self, now: u64) {
        self.stop_play();
        match crate::hda::record_start(self.choice) {
            Ok(name) => {
                kprintln!("recorder: recording from {}", name);
                self.from = name;
                self.state = State::Recording;
                self.busy = true;
            }
            Err(e) => self.message = Some((format!("Can't record: {}", e), now + 6 * HZ)),
        }
    }

    fn stop_recording(&mut self) {
        crate::hda::record_stop();
        self.busy = false;
        self.state = if self.pcm.is_empty() { State::Ready } else { State::Done };
        kprintln!("recorder: {} seconds recorded", self.seconds());
    }

    fn stop_play(&mut self) {
        if self.play.take().is_some() {
            crate::hda::stop(crate::hda::RECORDER);
        }
    }

    fn toggle_play(&mut self) {
        if self.play.is_some() {
            self.stop_play();
            return;
        }
        if self.pcm.is_empty() || !crate::hda::available() {
            return;
        }
        crate::hda::start(crate::hda::RECORDER);
        self.play = Some((0, crate::hda::write_pos()));
    }

    /// Called every tick: take what's been recorded, feed playback. True to redraw.
    pub fn tick(&mut self, now: u64) -> bool {
        let mut redraw = false;
        if self.state == State::Recording {
            let frames = crate::hda::record_take();
            if !frames.is_empty() {
                let mut peak = 0u32;
                for f in frames.chunks_exact(2) {
                    let m = ((f[0] as i32 + f[1] as i32) / 2) as i16;
                    self.pcm.push(m);
                    peak = peak.max(m.unsigned_abs() as u32);
                    if self.pcm.len() % PEAK_FRAMES == 0 {
                        let start = self.pcm.len() - PEAK_FRAMES;
                        let p = self.pcm[start..].iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
                        self.peaks.push(p);
                    }
                }
                self.level = peak.max(self.level * 7 / 8);
                redraw = true;
            }
            if self.pcm.len() >= MAX_FRAMES {
                self.stop_recording();
                self.message = Some((String::from("That's 20 minutes, the longest a recording can be"), now + 8 * HZ));
            }
        } else if self.level > 0 {
            self.level = self.level * 3 / 4;
            redraw = true;
        }
        if let Some((pos, _)) = self.play {
            if crate::hda::owner() != crate::hda::RECORDER {
                self.play = None;
                return true;
            }
            let n = crate::hda::wanted(crate::hda::RECORDER);
            if n > 0 {
                let end = (pos + n).min(self.pcm.len());
                let mut buf = Vec::with_capacity((end - pos) * 2);
                for &s in &self.pcm[pos..end] {
                    buf.push(s);
                    buf.push(s);
                }
                crate::hda::queue(crate::hda::RECORDER, &buf);
                self.play = Some((end, 0));
                if end >= self.pcm.len() && crate::hda::played() >= crate::hda::write_pos() {
                    self.stop_play();
                }
                redraw = true;
            }
        }
        if self.message.as_ref().is_some_and(|m| now >= m.1) {
            self.message = None;
            redraw = true;
        }
        redraw
    }

    /// The recording as a FLAC file (stereo, both channels the same).
    fn flac(&self) -> Vec<u8> {
        use crate::video::flac;
        let mut enc = flac::Encoder::new(RATE);
        let mut frames = Vec::new();
        let mut block = Vec::with_capacity(flac::BLOCK * 2);
        for chunk in self.pcm.chunks(flac::BLOCK) {
            block.clear();
            for &s in chunk {
                block.push(s);
                block.push(s);
            }
            frames.extend_from_slice(&enc.frame(&block));
        }
        let (y, m, d) = crate::rtc::date();
        let mut vc = Vec::new();
        let vendor = b"Theos Voice Recorder";
        vc.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        vc.extend_from_slice(vendor);
        let comments = [format!("TITLE=Recording {:04}-{:02}-{:02}", y, m, d), String::from("ALBUM=Recordings")];
        vc.extend_from_slice(&(comments.len() as u32).to_le_bytes());
        for c in &comments {
            vc.extend_from_slice(&(c.len() as u32).to_le_bytes());
            vc.extend_from_slice(c.as_bytes());
        }
        let mut out = Vec::with_capacity(frames.len() + 256);
        out.extend_from_slice(b"fLaC");
        out.extend_from_slice(&[0x00, 0, 0, 34]);
        out.extend_from_slice(&enc.streaminfo());
        let n = vc.len() as u32;
        out.extend_from_slice(&[0x84, (n >> 16) as u8, (n >> 8) as u8, n as u8]);
        out.extend_from_slice(&vc);
        out.extend_from_slice(&frames);
        out
    }

    /// The recording was kept (or couldn't be): start afresh, or say why.
    pub fn saved(&mut self, result: Result<String, String>, now: u64) {
        match result {
            Ok(name) => {
                self.message = Some((format!("Kept in Music, in Recordings: \"{}\"", name), now + 6 * HZ));
                self.pcm = Vec::new();
                self.peaks.clear();
                self.state = State::Ready;
            }
            Err(e) => self.message = Some((format!("Couldn't keep it: {}", e), now + 8 * HZ)),
        }
    }

    fn buttons(&self, r: Rect) -> Vec<(Btn, Rect)> {
        let y = r.y + r.h - 96;
        let list: &[Btn] = match self.state {
            State::Ready => &[Btn::Record],
            State::Recording => &[Btn::Pause, Btn::Stop],
            State::Paused => &[Btn::Resume, Btn::Stop],
            State::Done => &[Btn::Play, Btn::Keep, Btn::Delete, Btn::Record],
        };
        let w = 150;
        let total = list.len() as i32 * w + (list.len() as i32 - 1) * 14;
        let mut x = r.x + (r.w - total) / 2;
        let mut v = Vec::new();
        for &b in list {
            v.push((b, Rect::new(x, y, w, 52)));
            x += w + 14;
        }
        v.push((Btn::Input, Rect::new(r.x + r.w - 150, r.y + 18, 128, 34)));
        v
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect) {
        c.fill_rect(r.x, r.y, r.w, r.h, rgb(250, 250, 252));
        // The time, and what's happening.
        let secs = self.seconds();
        let time = format!("{}:{:02}", secs / 60, secs % 60);
        c.text(r.x + 26, r.y + 14, &time, Size::Large, true, if self.state == State::Recording { RED } else { INK });
        let status = match self.state {
            State::Ready => String::from("Press Record, then speak"),
            State::Recording => format!("Recording from {}", self.from),
            State::Paused => String::from("Paused"),
            State::Done => String::from(if self.play.is_some() { "Playing it back" } else { "Keep it, or throw it away" }),
        };
        c.text(r.x + 28, r.y + 66, &status, Size::Small, false, DIM);
        // Which microphone.
        let label = format!("Microphone: {}", self.input_name());
        let lw = text_width(&label, Size::Small, false);
        c.text(r.x + r.w - 164 - lw, r.y + 26, &label, Size::Small, false, DIM);
        // The level meter.
        let m = Rect::new(r.x + 26, r.y + 100, r.w - 52, 14);
        c.round_rect(m.x, m.y, m.w, m.h, 7, rgb(232, 235, 241));
        let lvl = (self.level.min(32767) as i64 * m.w as i64 / 32767) as i32;
        if lvl > 0 {
            let col = if self.level > 30000 { RED } else if self.level > 20000 { rgb(240, 170, 40) } else { rgb(60, 180, 100) };
            c.round_rect(m.x, m.y, lvl.max(14), m.h, 7, col);
        }
        // The recording's shape.
        let w = Rect::new(r.x + 26, r.y + 130, r.w - 52, (r.h - 130 - 120).max(60));
        c.round_rect(w.x, w.y, w.w, w.h, 12, rgb(238, 241, 247));
        let mid = w.y + w.h / 2;
        c.fill_rect(w.x + 10, mid, w.w - 20, 1, rgb(205, 210, 220));
        if !self.peaks.is_empty() {
            let cols = (w.w - 20) as usize;
            // Fill the width once there's more than about 10 seconds; before that, grow.
            let span = self.peaks.len().max(1000);
            for k in 0..cols {
                let a = k * span / cols;
                let b = ((k + 1) * span / cols).min(self.peaks.len());
                if a >= self.peaks.len() {
                    break;
                }
                let p = self.peaks[a..b.max(a + 1)].iter().copied().max().unwrap_or(0) as i32;
                let h = (p * (w.h / 2 - 6) / 32767).max(1);
                c.fill_rect(w.x + 10 + k as i32, mid - h, 1, 2 * h, if self.state == State::Recording { RED } else { ACCENT });
            }
            // Where playback is.
            if let Some((pos, _)) = self.play {
                let played = crate::hda::played() as usize;
                let at = pos.min(played.min(self.pcm.len()));
                let x = w.x + 10 + (at / PEAK_FRAMES * cols / span) as i32;
                c.fill_rect(x.min(w.x + w.w - 10), w.y + 6, 2, w.h - 12, INK);
            }
        } else {
            c.text_centered(w.x + w.w / 2, mid - 10, "The recording's shape shows here", Size::Small, false, DIM);
        }
        for (b, rr) in self.buttons(r) {
            let (label, main) = match b {
                Btn::Record => ("Record", true),
                Btn::Pause => ("Pause", false),
                Btn::Resume => ("Carry on", true),
                Btn::Stop => ("Stop", false),
                Btn::Play => (if self.play.is_some() { "Stop playing" } else { "Play" }, false),
                Btn::Keep => ("Keep", true),
                Btn::Delete => ("Throw away", false),
                Btn::Input => ("Change", false),
            };
            let bg = match (b, main) {
                (Btn::Record, _) => RED,
                (_, true) => ACCENT,
                _ => rgb(234, 237, 243),
            };
            c.round_rect(rr.x, rr.y, rr.w, rr.h, rr.h / 2, bg);
            let ink = if bg == rgb(234, 237, 243) { INK } else { rgb(255, 255, 255) };
            if b == Btn::Record {
                c.circle(rr.x + 30, rr.y + rr.h / 2, 8, rgb(255, 255, 255));
                c.text(rr.x + 48, rr.y + rr.h / 2 - 9, label, Size::Small, true, ink);
            } else {
                c.text_centered(rr.x + rr.w / 2, rr.y + rr.h / 2 - 9, label, Size::Small, true, ink);
            }
        }
        if let Some((m, _)) = &self.message {
            c.text_centered(r.x + r.w / 2, r.y + r.h - 34, m, Size::Small, false, INK);
        } else if self.state == State::Ready {
            c.text_centered(r.x + r.w / 2, r.y + r.h - 34, "Space starts and pauses recording", Size::Small, false, DIM);
        }
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, now: u64) -> RecorderAction {
        let Some((b, _)) = self.buttons(r).into_iter().find(|(_, rr)| rr.contains(x, y)) else { return RecorderAction::None };
        self.press(b, now)
    }

    fn press(&mut self, b: Btn, now: u64) -> RecorderAction {
        match b {
            Btn::Record => {
                if self.state == State::Done {
                    // A new recording: the last one hasn't been kept.
                    self.pcm.clear();
                    self.peaks.clear();
                }
                self.start_recording(now);
            }
            Btn::Pause => {
                crate::hda::record_stop();
                self.busy = false;
                self.state = State::Paused;
            }
            Btn::Resume => self.start_recording(now),
            Btn::Stop => self.stop_recording(),
            Btn::Play => self.toggle_play(),
            Btn::Keep => {
                self.stop_play();
                let (y, m, d) = crate::rtc::date();
                let (hh, mm, ss) = crate::rtc::time();
                let name = format!("Recording {:04}-{:02}-{:02} {:02}.{:02}.{:02}.flac", y, m, d, hh, mm, ss);
                return RecorderAction::Save(name, self.flac());
            }
            Btn::Delete => {
                self.stop_play();
                self.pcm = Vec::new();
                self.peaks.clear();
                self.state = State::Ready;
                self.message = Some((String::from("Thrown away"), now + 3 * HZ));
            }
            Btn::Input => {
                if self.state == State::Recording {
                    return RecorderAction::None;
                }
                self.inputs = crate::hda::inputs();
                // Chosen by itself, then each input in turn.
                let keys: Vec<u32> = core::iter::once(crate::hda::AUTO).chain(self.inputs.iter().map(|i| i.key)).collect();
                let at = keys.iter().position(|&k| k == self.choice).unwrap_or(0);
                self.choice = keys[(at + 1) % keys.len()];
                if self.inputs.is_empty() {
                    self.message = Some((String::from("No microphone found: plug one in"), now + 5 * HZ));
                }
            }
        }
        RecorderAction::Redraw
    }

    pub fn on_key(&mut self, sc: u8, now: u64) -> Option<RecorderAction> {
        match sc {
            0x39 => Some(match self.state {
                State::Ready | State::Done => self.press(Btn::Record, now),
                State::Recording => self.press(Btn::Pause, now),
                State::Paused => self.press(Btn::Resume, now),
            }),
            _ => None,
        }
    }
}
