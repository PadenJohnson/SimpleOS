//! Reading aloud, playing (the voices themselves are in `speech`): an app hands over text,
//! which is split into sentences; each is made into sound before it's needed and played
//! through the sound output (as the "speech" player, so music pauses meanwhile). The desktop
//! shows the sentence being read in a bar above the taskbar, with Back, Pause, Next and Stop,
//! and apps can follow along (Books turns its pages).
//!
//! Two voices:
//! - **The natural voice** (`speech::vits`), when a Piper voice is in Solon storage's Voices
//!   folder or the stick's "voices" folder (a new Solon stick has one). Found 10 seconds after
//!   start and read a piece at a time from the main loop (it's tens of megabytes), then made
//!   ready on another core. Its sentences are made on the other cores, the next one while
//!   this one plays; the last few are kept, so Back is instant.
//! - **The built-in voice** (`speech::synth`), made on the spot, when there's no natural voice,
//!   it's switched off in Settings, or the processor has a single core.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use spin::{Mutex, Once};

use crate::fs::DirEntry;
use crate::hda;
use crate::library::Storage;
use crate::speech::{self, ipa::Lexicon, vits, Sentence, Voice};
use crate::usb::Usb;

/// Who asked for the reading (so an app can follow its own and go on at the end).
pub const BOOKS: u32 = 1;
pub const ENCYCLOPEDIA: u32 = 2;
pub const DOCUMENTS: u32 = 3;
pub const NOTICE: u32 = 4;
pub const SAMPLE: u32 = 5;

/// The sound output's rate.
const OUT_RATE: u32 = 48_000;
/// Sentences kept made behind the one playing (for Back) and ahead of it.
const KEEP_BEHIND: usize = 3;
const MAKE_AHEAD: usize = 1;

struct Speaking {
    from: u32,
    sentences: Vec<Sentence>,
    /// The sentence being queued, and how far (frames of `pcm`).
    at: usize,
    pcm: Arc<Vec<i16>>,
    pos: usize,
    /// Where each queued sentence starts playing (frames since the output started).
    starts: Vec<(usize, u64)>,
    paused: bool,
    /// The natural voice reading it, or waiting for it to be ready (then the built-in one
    /// takes over if it can't be).
    natural: Option<Arc<vits::Voice>>,
    waiting: bool,
    /// This reading's number (sentences made for an earlier one are thrown away).
    id: u64,
    /// `pcm` holds sentence `at` (false: it's still being made).
    have: bool,
}

static NOW: Mutex<Option<Speaking>> = Mutex::new(None);
static VOICE: Mutex<Voice> = Mutex::new(Voice::LOWER);
/// Readings that ran to their end, not yet noticed by whoever asked (by `from`).
static FINISHED: Mutex<u32> = Mutex::new(0);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub fn set_voice(v: Voice) {
    *VOICE.lock() = v;
}

// ---- the natural voice --------------------------------------------------------------------------

static LEXICON_XZ: &[u8] = include_bytes!("../assets/speech/lexicon.tsv.xz");
static LEX: Once<Option<Lexicon>> = Once::new();

/// The pronouncing dictionary (unpacked the first time it's needed: a fraction of a second).
fn lexicon() -> Option<&'static Lexicon> {
    LEX.call_once(|| {
        let t0 = crate::cpu::now_us();
        let l = Lexicon::new(LEXICON_XZ, crate::xz::decompress);
        if let Some(l) = &l {
            kprintln!("speech: pronouncing dictionary of {} words ready ({} ms)", l.len(), (crate::cpu::now_us() - t0) / 1000);
        }
        l
    })
    .as_ref()
}

/// Where a voice file is.
#[derive(Clone)]
enum Place {
    Storage(DirEntry),
    Boot(DirEntry),
}

/// What Settings shows about the natural voice.
#[derive(Clone, PartialEq)]
pub enum Natural {
    /// Not looked for yet.
    Unknown,
    Missing,
    /// Found, not read yet: its name and where.
    Found(String, &'static str),
    /// Being read (percent) or made ready.
    Loading(String, u32),
    Ready(String),
    Failed(String, String),
}

struct NatState {
    status: Natural,
    place: Option<Place>,
    size: u64,
    json: String,
    data: Vec<u8>,
    voice: Option<Arc<vits::Voice>>,
    /// Being made ready on another core.
    parsing: bool,
}

static NAT: Mutex<NatState> = Mutex::new(NatState { status: Natural::Unknown, place: None, size: 0, json: String::new(), data: Vec::new(), voice: None, parsing: false });
/// The setting (Settings > Sound > Natural voice).
static NATURAL_ON: AtomicBool = AtomicBool::new(true);
/// Set when the voice has been made ready (or failed) on another core.
static PARSED: Mutex<Option<Result<vits::Voice, &'static str>>> = Mutex::new(None);

pub fn set_natural(on: bool) {
    NATURAL_ON.store(on, SeqCst);
    // Switched on again after nothing was found: look again.
    if on {
        let mut n = NAT.lock();
        if n.status == Natural::Missing {
            n.status = Natural::Unknown;
        }
    }
}

pub fn natural_status() -> Natural {
    NAT.lock().status.clone()
}

/// The natural voice works on this computer: it needs another core to make its sentences.
fn natural_possible() -> bool {
    crate::smp::threads() >= 2
}

/// Look for a voice: "name.onnx" and "name.onnx.json" in Solon storage's Voices folder, or
/// the stick's "voices" folder.
fn find(storage: &mut Storage, usb: &mut Usb) -> Natural {
    let pick = |list: &[DirEntry]| -> Option<(DirEntry, DirEntry)> {
        let mut onnx: Vec<&DirEntry> = list.iter().filter(|e| !e.is_dir && e.name.to_ascii_lowercase().ends_with(".onnx")).collect();
        onnx.sort_by(|a, b| a.name.cmp(&b.name));
        onnx.into_iter().find_map(|o| {
            let want = format!("{}.json", o.name).to_ascii_lowercase();
            list.iter().find(|e| e.name.to_ascii_lowercase() == want).map(|j| (o.clone(), j.clone()))
        })
    };
    let mut n = NAT.lock();
    let name_of = |e: &DirEntry| String::from(e.name.trim_end_matches(".onnx").trim_end_matches(".ONNX"));
    if storage.library.is_some() {
        let found = (|| {
            let root = storage.root(usb).ok()?;
            let dir = storage.list(usb, &root).ok()?.into_iter().find(|e| e.is_dir && e.name.eq_ignore_ascii_case("Voices"))?;
            let list = storage.list(usb, &dir).ok()?;
            let (o, j) = pick(&list)?;
            let json = storage.read_file(usb, &j).ok()?;
            Some((o, json))
        })();
        if let Some((o, json)) = found {
            n.json = String::from_utf8_lossy(&json).into_owned();
            n.size = o.size;
            n.status = Natural::Found(name_of(&o), "Solon storage");
            n.place = Some(Place::Storage(o));
            return n.status.clone();
        }
    }
    if let Ok(list) = crate::display::boot_folder(storage, usb, "voices") {
        if let Some((o, j)) = pick(&list) {
            if let Some(json) = crate::display::boot_read_part(storage, usb, &j, 0, j.size as usize) {
                n.json = String::from_utf8_lossy(&json).into_owned();
                n.size = o.size;
                n.status = Natural::Found(name_of(&o), "the Solon stick");
                n.place = Some(Place::Boot(o));
                return n.status.clone();
            }
        }
    }
    n.status = Natural::Missing;
    Natural::Missing
}

/// From the main loop: look for the natural voice (10 seconds after start), then read it a
/// piece at a time (4 MB a call: a short pause each) and have another core make it ready.
/// True when what Settings shows changed.
pub fn load_step(storage: &mut Storage, usb: &mut Usb, now: u64) -> bool {
    if !NATURAL_ON.load(SeqCst) || !natural_possible() {
        return false;
    }
    // Made ready (or not) on the other core.
    if let Some(r) = PARSED.lock().take() {
        let mut n = NAT.lock();
        n.parsing = false;
        let name = match &n.status {
            Natural::Loading(s, _) | Natural::Found(s, _) => s.clone(),
            _ => String::from("voice"),
        };
        match r {
            Ok(v) => {
                kprintln!("speech: natural voice \"{}\" ready ({} Hz)", name, v.rate);
                n.voice = Some(Arc::new(v));
                n.status = Natural::Ready(name);
            }
            Err(e) => {
                kprintln!("speech: natural voice \"{}\" can't be used: {}", name, e);
                n.status = Natural::Failed(name, String::from(e));
            }
        }
        return true;
    }
    let status = NAT.lock().status.clone();
    match status {
        Natural::Unknown if now >= 10 * crate::interrupts::HZ || waiting_reading() => {
            let s = find(storage, usb);
            kprintln!("speech: natural voice: {}", match &s {
                Natural::Found(name, place) => format!("\"{}\" in {}", name, place),
                _ => String::from("none (a Piper voice in the Voices folder would be one)"),
            });
            true
        }
        Natural::Found(name, _) => {
            NAT.lock().status = Natural::Loading(name, 0);
            true
        }
        Natural::Loading(name, _) => {
            let mut n = NAT.lock();
            if n.parsing {
                return false;
            }
            let (place, size, at) = (n.place.clone(), n.size, n.data.len() as u64);
            if at < size {
                let len = (size - at).min(4 << 20) as usize;
                drop(n);
                let part = match &place {
                    Some(Place::Storage(e)) => storage.read_part(usb, e, at, len).ok(),
                    Some(Place::Boot(e)) => crate::display::boot_read_part(storage, usb, e, at, len),
                    None => None,
                };
                let mut n = NAT.lock();
                match part {
                    Some(p) if !p.is_empty() => {
                        n.data.extend_from_slice(&p);
                        let pct = (n.data.len() as u64 * 100 / size.max(1)) as u32;
                        n.status = Natural::Loading(name, pct.min(99));
                    }
                    _ => {
                        n.status = Natural::Failed(name, String::from("its file couldn't be read"));
                        n.data = Vec::new();
                    }
                }
                return true;
            }
            // All read: made ready on another core (it takes a moment). The task takes the
            // file's bytes when it starts, so if no core is free they stay for next time.
            n.parsing = true;
            drop(n);
            let task: crate::smp::Task = Box::new(move || {
                let (data, json) = {
                    let mut n = NAT.lock();
                    (core::mem::take(&mut n.data), n.json.clone())
                };
                let v = vits::Voice::load(&data, &json);
                drop(data);
                *PARSED.lock() = Some(v);
            });
            if crate::smp::spawn(task).is_err() {
                NAT.lock().parsing = false;
            }
            let _ = name;
            false
        }
        _ => false,
    }
}

/// Boot option "saytest": two test sentences read aloud 20 seconds after start (for checking
/// the voices in QEMU: `test.sh --sound`, then tools/speechtest/hear.py).
pub static SAY_TEST: AtomicBool = AtomicBool::new(false);

pub fn say_test_tick(now: u64) {
    if now >= 20 * crate::interrupts::HZ && SAY_TEST.swap(false, SeqCst) {
        say(SAMPLE, "The birch canoe slid on the smooth planks. Glue the sheet to the dark blue background.");
    }
}

fn waiting_reading() -> bool {
    NOW.lock().as_ref().is_some_and(|s| s.waiting)
}

// ---- making sentences with the natural voice ----------------------------------------------------

/// A sentence made by the natural voice, ready to play: (reading, sentence, sound).
static MADE: Mutex<Vec<(u64, usize, Arc<Vec<i16>>)>> = Mutex::new(Vec::new());
/// A sentence is being made on another core.
static MAKING: AtomicBool = AtomicBool::new(false);

/// Have the next sentence that isn't made yet made on another core (one at a time).
fn make_ahead(s: &Speaking) {
    let Some(voice) = s.natural.clone() else { return };
    if MAKING.load(SeqCst) {
        return;
    }
    let want = {
        let made = MADE.lock();
        (s.at..(s.at + 1 + MAKE_AHEAD).min(s.sentences.len())).find(|k| !made.iter().any(|m| m.0 == s.id && m.1 == *k))
    };
    let Some(k) = want else { return };
    let ipa = s.sentences[k].ipa.clone();
    let (id, slow) = (s.id, VOICE.lock().slow);
    MAKING.store(true, SeqCst);
    let task: crate::smp::Task = Box::new(move || {
        let t0 = crate::cpu::now_us();
        let ids = voice.phoneme_ids(&ipa);
        let seed = ipa.bytes().fold(k as u64 + 1, |h, b| h.wrapping_mul(31).wrapping_add(b as u64));
        let mono = voice.speak_with(&ids, voice.noise_scale, voice.length_scale * slow, voice.noise_w, seed);
        let pcm = to_output(&mono, voice.rate);
        let ms = (crate::cpu::now_us() - t0) / 1000;
        kprintln!("speech: sentence {} made in {} ms ({} ms of speech)", k + 1, ms, mono.len() as u64 * 1000 / voice.rate.max(1) as u64);
        MADE.lock().push((id, k, Arc::new(pcm)));
        MAKING.store(false, SeqCst);
    });
    if crate::smp::spawn(task).is_err() {
        MAKING.store(false, SeqCst);
    }
}

/// The voice's sound (-1 to 1 at `rate`) as the output takes it: 48 kHz stereo, as loud as it
/// can be without clipping (as Piper does), but never raised more than 8 times.
fn to_output(mono: &[f32], rate: u32) -> Vec<i16> {
    let peak = mono.iter().fold(0.0f32, |m, &x| m.max(x.abs())).max(1.0 / 8.0);
    let gain = 0.9 * 32767.0 / peak;
    let n = (mono.len() as u64 * OUT_RATE as u64 / rate.max(1) as u64) as usize;
    let mut out = Vec::with_capacity(n * 2);
    let step = rate as f32 / OUT_RATE as f32;
    for i in 0..n {
        let x = i as f32 * step;
        let k = x as usize;
        let f = x - k as f32;
        let a = mono.get(k).copied().unwrap_or(0.0);
        let b = mono.get(k + 1).copied().unwrap_or(0.0);
        let v = ((a + (b - a) * f) * gain) as i16;
        out.push(v);
        out.push(v);
    }
    out
}

// ---- reading ------------------------------------------------------------------------------------

/// Read `text` aloud (whatever was being read stops).
pub fn say(from: u32, text: &str) {
    if !hda::available() {
        return;
    }
    let natural_wanted = NATURAL_ON.load(SeqCst) && natural_possible();
    let status = natural_status();
    let natural = if natural_wanted { NAT.lock().voice.clone() } else { None };
    // Found and on its way: wait for it rather than start in the other voice.
    let waiting = natural.is_none() && natural_wanted && matches!(status, Natural::Unknown | Natural::Found(..) | Natural::Loading(..));
    let lex = if natural.is_some() || waiting { lexicon() } else { None };
    let sentences = speech::text::prepare_with(text, lex);
    if sentences.is_empty() {
        return;
    }
    kprintln!("speech: reading {} sentence(s) aloud{}", sentences.len(), if natural.is_some() { " (natural voice)" } else if waiting { " (waiting for the natural voice)" } else { "" });
    *FINISHED.lock() &= !(1 << from);
    let id = NEXT_ID.fetch_add(1, SeqCst);
    MADE.lock().clear();
    hda::start(hda::SPEECH);
    let mut s = Speaking { from, sentences, at: 0, pcm: Arc::new(Vec::new()), pos: 0, starts: Vec::new(), paused: false, natural, waiting, id, have: false };
    render(&mut s);
    *NOW.lock() = Some(s);
}

pub fn stop() {
    if NOW.lock().take().is_some() {
        hda::stop(hda::SPEECH);
        MADE.lock().clear();
    }
}

pub fn active() -> bool {
    NOW.lock().is_some()
}

/// Reading for `from` right now.
pub fn reading_for(from: u32) -> bool {
    NOW.lock().as_ref().is_some_and(|s| s.from == from)
}

/// The reading `from` asked for ran to its end (true once).
pub fn finished(from: u32) -> bool {
    let mut f = FINISHED.lock();
    let was = *f & (1 << from) != 0;
    *f &= !(1 << from);
    was
}

/// What's being read: the sentence (as written) and where it starts in their text,
/// which sentence of how many, and whether it's paused.
pub struct State {
    pub sentence: String,
    pub start: usize,
    pub index: usize,
    pub count: usize,
    pub paused: bool,
}

pub fn state() -> Option<State> {
    let g = NOW.lock();
    let s = g.as_ref()?;
    let k = heard(s);
    let cur = &s.sentences[k.min(s.sentences.len() - 1)];
    Some(State { sentence: cur.text.clone(), start: cur.start, index: k, count: s.sentences.len(), paused: s.paused })
}

/// The sentence the speakers are playing now (queued ones are a little ahead).
fn heard(s: &Speaking) -> usize {
    if s.paused {
        return s.at;
    }
    let played = hda::played();
    s.starts.iter().rev().find(|(_, f)| *f <= played).map(|(k, _)| *k).unwrap_or(s.at)
}

pub fn toggle_pause() {
    let mut g = NOW.lock();
    let Some(s) = g.as_mut() else { return };
    if s.paused {
        // Go on from the start of the sentence that was playing.
        s.paused = false;
        hda::start(hda::SPEECH);
        render(s);
    } else {
        s.at = heard(s);
        s.paused = true;
        hda::stop(hda::SPEECH);
    }
}

/// Go back (-1) or on (+1) a sentence.
pub fn step(delta: i32) {
    let mut g = NOW.lock();
    let Some(s) = g.as_mut() else { return };
    let k = (heard(s) as i32 + delta).clamp(0, s.sentences.len() as i32 - 1) as usize;
    s.at = k;
    s.starts.clear();
    if !s.paused {
        // Start the sentence afresh (what was queued is dropped).
        hda::stop(hda::SPEECH);
        hda::start(hda::SPEECH);
        render(s);
    }
}

/// Get the sound of sentence `at` (48 kHz stereo) into `pcm`: the built-in voice makes it
/// now; the natural voice's is taken if it's been made (else `have` stays false and it's
/// asked for).
fn render(s: &mut Speaking) {
    s.pos = 0;
    s.have = false;
    if s.waiting {
        return;
    }
    if s.natural.is_some() {
        let found = MADE.lock().iter().find(|m| m.0 == s.id && m.1 == s.at).map(|m| m.2.clone());
        match found {
            Some(pcm) => {
                s.pcm = pcm;
                s.have = true;
                // Keep a few behind for Back; forget the rest.
                let (id, at) = (s.id, s.at);
                MADE.lock().retain(|m| m.0 == id && m.1 + KEEP_BEHIND >= at && m.1 <= at + MAKE_AHEAD + 1);
                s.starts.retain(|(k, _)| *k < at);
                s.starts.push((at, hda::write_pos()));
            }
            None => s.pcm = Arc::new(Vec::new()),
        }
        make_ahead(s);
        return;
    }
    let v = *VOICE.lock();
    let Some(sen) = s.sentences.get(s.at) else { return };
    let mono = speech::synth::render(&sen.phones, sen.question, &v);
    let mut pcm = Vec::with_capacity(mono.len() * 6);
    for k in 0..mono.len() {
        let a = mono[k] as i32;
        let b = mono.get(k + 1).copied().unwrap_or(0) as i32;
        for j in 0..3 {
            let x = (a * (3 - j) + b * j) / 3;
            pcm.push(x as i16);
            pcm.push(x as i16);
        }
    }
    s.pcm = Arc::new(pcm);
    s.have = true;
    s.starts.retain(|(k, _)| *k < s.at);
    s.starts.push((s.at, hda::write_pos()));
}

/// Keep the sound output fed. True when what's shown changed (the sentence, or the end).
pub fn tick() -> bool {
    let mut g = NOW.lock();
    let Some(s) = g.as_mut() else { return false };
    if s.paused {
        return false;
    }
    // Another player took the sound (music started): stop reading.
    if hda::owner() != hda::SPEECH {
        *g = None;
        return true;
    }
    // Waiting for the natural voice: it's ready, or it can't be.
    if s.waiting {
        let st = natural_status();
        match st {
            Natural::Ready(_) => {
                s.natural = NAT.lock().voice.clone();
                s.waiting = false;
                kprintln!("speech: the natural voice is ready: reading");
                render(s);
            }
            Natural::Missing | Natural::Failed(..) => {
                // The built-in voice instead (its sounds were prepared too).
                s.waiting = false;
                render(s);
            }
            _ => {
                // (Silence meanwhile: an output left without sound plays its old buffer again.)
                let want = hda::wanted(hda::SPEECH);
                if want > 0 {
                    hda::queue(hda::SPEECH, &alloc::vec![0i16; want.min(2400) * 2]);
                }
                return false;
            }
        }
    }
    let before = heard(s);
    let mut want = hda::wanted(hda::SPEECH);
    while want > 0 {
        if !s.have {
            // Still being made on another core: silence meanwhile (an output left without
            // sound plays its old buffer again).
            render(s);
            if !s.have {
                hda::queue(hda::SPEECH, &alloc::vec![0i16; want.min(2400) * 2]);
                break;
            }
        }
        let frames = s.pcm.len() / 2;
        if s.pos >= frames {
            if s.at + 1 >= s.sentences.len() {
                // Done once the last of it has played.
                if hda::played() >= hda::write_pos() {
                    let from = s.from;
                    *g = None;
                    drop(g);
                    hda::stop(hda::SPEECH);
                    MADE.lock().clear();
                    *FINISHED.lock() |= 1 << from;
                    return true;
                }
                // Silence while the end plays out.
                let quiet = alloc::vec![0i16; want.min(2400) * 2];
                hda::queue(hda::SPEECH, &quiet);
                break;
            }
            s.at += 1;
            render(s);
            continue;
        }
        let n = want.min(frames - s.pos);
        hda::queue(hda::SPEECH, &s.pcm[s.pos * 2..(s.pos + n) * 2]);
        s.pos += n;
        want -= n;
    }
    // (Keep the next one coming.)
    if s.natural.is_some() {
        make_ahead(s);
    }
    heard(s) != before
}
