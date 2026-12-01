//! Reading aloud, playing (the voice itself is `speech`): an app hands over text, which is
//! split into sentences; each is made into sound just before it's needed and played through
//! the sound output (as the "speech" player, so music pauses meanwhile). The desktop shows
//! the sentence being read in a bar above the taskbar, with Back, Pause, Next and Stop, and
//! apps can follow along (Books turns its pages).

use alloc::string::String;
use alloc::vec::Vec;
use spin::Mutex;

use crate::hda;
use crate::speech::{self, Sentence, Voice};

/// Who asked for the reading (so an app can follow its own and go on at the end).
pub const BOOKS: u32 = 1;
pub const ENCYCLOPEDIA: u32 = 2;
pub const DOCUMENTS: u32 = 3;
pub const NOTICE: u32 = 4;
pub const SAMPLE: u32 = 5;

struct Speaking {
    from: u32,
    sentences: Vec<Sentence>,
    /// The sentence being queued, and how far (frames of `pcm`).
    at: usize,
    pcm: Vec<i16>,
    pos: usize,
    /// Where each queued sentence starts playing (frames since the output started).
    starts: Vec<(usize, u64)>,
    paused: bool,
}

static NOW: Mutex<Option<Speaking>> = Mutex::new(None);
static VOICE: Mutex<Voice> = Mutex::new(Voice::LOWER);
/// Readings that ran to their end, not yet noticed by whoever asked (by `from`).
static FINISHED: Mutex<u32> = Mutex::new(0);

pub fn set_voice(v: Voice) {
    *VOICE.lock() = v;
}

/// Read `text` aloud (whatever was being read stops).
pub fn say(from: u32, text: &str) {
    let sentences = speech::prepare(text);
    if sentences.is_empty() || !hda::available() {
        return;
    }
    kprintln!("speech: reading {} sentence(s) aloud", sentences.len());
    *FINISHED.lock() &= !(1 << from);
    hda::start(hda::SPEECH);
    let mut s = Speaking { from, sentences, at: 0, pcm: Vec::new(), pos: 0, starts: Vec::new(), paused: false };
    render(&mut s);
    *NOW.lock() = Some(s);
}

pub fn stop() {
    if NOW.lock().take().is_some() {
        hda::stop(hda::SPEECH);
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

/// Make the sound of sentence `at` (48 kHz stereo, from the voice's 16 kHz).
fn render(s: &mut Speaking) {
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
    s.pcm = pcm;
    s.pos = 0;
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
    let before = heard(s);
    let mut want = hda::wanted(hda::SPEECH);
    while want > 0 {
        let frames = s.pcm.len() / 2;
        if s.pos >= frames {
            if s.at + 1 >= s.sentences.len() {
                // Done once the last of it has played.
                if hda::played() >= hda::write_pos() {
                    let from = s.from;
                    *g = None;
                    drop(g);
                    hda::stop(hda::SPEECH);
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
    heard(s) != before
}
