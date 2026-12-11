//! Words to the phonemes a natural voice takes: American English in the International
//! Phonetic Alphabet, written as espeak-ng writes it (Piper's voices were trained on
//! espeak-ng's phonemes, so they sound best given the same), stress marks before the
//! stressed vowel.
//!
//! - The pronouncing dictionary (`assets/speech/lexicon.tsv.xz`, 124,099 words: every word
//!   of the CMU Pronouncing Dictionary's list, each as espeak-ng says it on its own; made by
//!   `tools/speechtest/mklexicon.sh`).
//! - Short everyday words (the, of, to, a, and...) as espeak-ng says them inside a sentence:
//!   unstressed, often with a weaker vowel.
//! - A word not in the dictionary: its plural or possessive ending taken off and put back,
//!   or else Theos's own letter-to-sound rules (`rules.rs`), turned into IPA.

use alloc::string::String;
use alloc::vec::Vec;

/// The dictionary: sorted "word<TAB>phonemes" lines, and where each line starts.
pub struct Lexicon {
    text: Vec<u8>,
    lines: Vec<u32>,
}

impl Lexicon {
    /// From the compressed dictionary (`decompress`: an xz decoder).
    pub fn new(xz: &[u8], decompress: fn(&[u8], usize) -> Option<Vec<u8>>) -> Option<Lexicon> {
        let text = decompress(xz, xz.len() * 5)?;
        let mut lines = Vec::with_capacity(130_000);
        let mut start = 0usize;
        for (i, &b) in text.iter().enumerate() {
            if b == b'\n' {
                if i > start {
                    lines.push(start as u32);
                }
                start = i + 1;
            }
        }
        Some(Lexicon { text, lines })
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    fn line(&self, k: usize) -> (&[u8], &[u8]) {
        let s = self.lines[k] as usize;
        let e = self.text[s..].iter().position(|&b| b == b'\n').map_or(self.text.len(), |p| s + p);
        let l = &self.text[s..e];
        match l.iter().position(|&b| b == b'\t') {
            Some(t) => (&l[..t], &l[t + 1..]),
            None => (l, &[]),
        }
    }

    /// A word's phonemes (the word in small letters).
    pub fn get(&self, word: &str) -> Option<&str> {
        let w = word.as_bytes();
        let k = self.lines.binary_search_by(|&s| {
            let s = s as usize;
            let end = self.text[s..].iter().position(|&b| b == b'\t' || b == b'\n').map_or(self.text.len(), |p| s + p);
            self.text[s..end].cmp(w)
        });
        let k = k.ok()?;
        core::str::from_utf8(self.line(k).1).ok()
    }
}

/// Everyday words, as espeak-ng says them inside a sentence.
const SHORT: &[(&str, &str)] = &[
    ("a", "ɐ"),
    ("am", "æm"),
    ("an", "ɐn"),
    ("and", "ænd"),
    ("are", "ɑːɹ"),
    ("as", "æz"),
    ("at", "æt"),
    ("be", "biː"),
    ("been", "bɪn"),
    ("but", "bʌt"),
    ("by", "baɪ"),
    ("can", "kæn"),
    ("could", "kʊd"),
    ("did", "dɪd"),
    ("do", "duː"),
    ("does", "dʌz"),
    ("for", "fɔːɹ"),
    ("from", "fɹʌm"),
    ("had", "hæd"),
    ("has", "hæz"),
    ("have", "hæv"),
    ("he", "hiː"),
    ("her", "hɜː"),
    ("him", "hɪm"),
    ("his", "hɪz"),
    ("i", "aɪ"),
    ("in", "ɪn"),
    ("into", "ɪntʊ"),
    ("is", "ɪz"),
    ("it", "ɪt"),
    ("it's", "ɪts"),
    ("its", "ɪts"),
    ("may", "meɪ"),
    ("me", "miː"),
    ("might", "maɪt"),
    ("must", "mʌst"),
    ("my", "maɪ"),
    ("nor", "nɔːɹ"),
    ("of", "ʌv"),
    ("on", "ɔn"),
    ("or", "ɔːɹ"),
    ("our", "aʊɚ"),
    ("shall", "ʃæl"),
    ("she", "ʃiː"),
    ("should", "ʃʊd"),
    ("so", "soʊ"),
    ("than", "ðɐn"),
    ("that", "ðæt"),
    ("the", "ðə"),
    ("their", "ðɛɹ"),
    ("them", "ðɛm"),
    ("then", "ðɛn"),
    ("there", "ðɛɹ"),
    ("they", "ðeɪ"),
    ("to", "tə"),
    ("us", "ʌs"),
    ("was", "wʌz"),
    ("we", "wiː"),
    ("were", "wɜː"),
    ("will", "wɪl"),
    ("with", "wɪð"),
    ("would", "wʊd"),
    ("you", "juː"),
    ("your", "jʊɹ"),
];

fn short(w: &str) -> Option<&'static str> {
    SHORT.binary_search_by(|(k, _)| (*k).cmp(w)).ok().map(|i| SHORT[i].1)
}

/// Theos's own sound codes (`synth::PHONES`) as IPA, for words the dictionary hasn't got.
fn from_code(code: &str, stressed: bool) -> &'static str {
    match (code, stressed) {
        ("IY", true) => "iː",
        ("IY", false) => "i",
        ("IH", _) => "ɪ",
        ("EH", _) => "ɛ",
        ("AE", _) => "æ",
        ("AA", _) => "ɑː",
        ("AH", true) => "ʌ",
        ("AH", false) => "ə",
        ("AO", _) => "ɔː",
        ("UH", _) => "ʊ",
        ("UW", _) => "uː",
        ("ER", true) => "ɜː",
        ("ER", false) => "ɚ",
        ("AX", _) => "ə",
        ("EY", _) => "eɪ",
        ("AY", _) => "aɪ",
        ("OY", _) => "ɔɪ",
        ("AW", _) => "aʊ",
        ("OW", _) => "oʊ",
        ("w", _) | ("WH", _) => "w",
        ("y", _) => "j",
        ("r", _) => "ɹ",
        ("l", _) => "l",
        ("m", _) => "m",
        ("n", _) => "n",
        ("NG", _) => "ŋ",
        ("f", _) => "f",
        ("v", _) => "v",
        ("TH", _) => "θ",
        ("DH", _) => "ð",
        ("s", _) => "s",
        ("z", _) => "z",
        ("SH", _) => "ʃ",
        ("ZH", _) => "ʒ",
        ("h", _) => "h",
        ("p", _) => "p",
        ("b", _) => "b",
        ("t", _) => "t",
        ("d", _) => "d",
        ("k", _) => "k",
        ("g", _) => "ɡ",
        ("CH", _) => "tʃ",
        ("j", _) => "dʒ",
        _ => "",
    }
}

/// The last sound of some phonemes, for choosing an ending: hissing (s z ʃ ʒ tʃ dʒ),
/// voiceless (p t k f θ), or other.
fn ending_after(ipa: &str) -> &'static str {
    let last = ipa.trim_end_matches(['ˈ', 'ˌ', 'ː']).chars().last().unwrap_or('a');
    match last {
        's' | 'z' | 'ʃ' | 'ʒ' => "ᵻz",
        'p' | 't' | 'k' | 'f' | 'θ' => "s",
        _ => "z",
    }
}

/// A word's phonemes. `spell`: say its letters (an acronym, a single letter).
pub fn word(lex: &Lexicon, w: &str, spell: bool) -> String {
    let w = w.to_lowercase();
    if spell {
        let mut out = String::new();
        for c in w.chars().filter(|c| c.is_alphabetic()) {
            let mut buf = [0u8; 4];
            let letter: &str = c.encode_utf8(&mut buf);
            if letter == "a" {
                out.push_str("ˈeɪ");
            } else if let Some(p) = lex.get(letter) {
                out.push_str(p);
            }
        }
        return out;
    }
    if let Some(s) = short(&w) {
        return String::from(s);
    }
    if let Some(p) = lex.get(&w) {
        return String::from(p);
    }
    // Plurals and possessives of words it has.
    for (end, keep) in [("'s", 2), ("s'", 2), ("s", 1), ("es", 2)] {
        if let Some(base) = w.strip_suffix(end) {
            if base.len() >= 2 {
                if let Some(p) = lex.get(base) {
                    let _ = keep;
                    let mut out = String::from(p);
                    out.push_str(if end == "s'" { "" } else { ending_after(p) });
                    return out;
                }
            }
        }
    }
    // Theos's letter-to-sound rules, with the stress on the first strong vowel.
    let code = super::rules::translate(&w);
    let mut ph: Vec<(u8, bool)> = Vec::new();
    super::text::parse_codes(&code, &mut ph);
    let first_strong = ph.iter().position(|(p, _)| super::synth::is_vowel(*p) && super::synth::PHONES[*p as usize].code != "AX");
    let marked = ph.iter().any(|x| x.1);
    let mut out = String::new();
    for (k, (p, s)) in ph.iter().enumerate() {
        let stressed = if marked { *s } else { Some(k) == first_strong };
        if stressed && super::synth::is_vowel(*p) {
            out.push('ˈ');
        }
        out.push_str(from_code(super::synth::PHONES[*p as usize].code, stressed));
    }
    out
}
