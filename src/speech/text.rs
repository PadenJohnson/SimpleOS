//! From written text to what's said: sentences (with the words as written, to show while
//! they're read), then each word as sounds with its stress. Numbers, years, money, times,
//! percentages, ordinals, Roman numerals after "Chapter", common abbreviations and
//! acronyms become words first.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::words;

/// One sound, as the synthesizer takes it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Phone {
    /// Index into `synth::PHONES`.
    pub p: u8,
    /// The stressed vowel of a word.
    pub stress: bool,
    /// The first sound of a word.
    pub word_start: bool,
    /// Silence after it (milliseconds): commas, colons and the like.
    pub pause: u16,
}

pub struct Sentence {
    /// As written (shown on screen while it's read), and where it starts in the text given
    /// (bytes).
    pub text: String,
    pub start: usize,
    pub phones: Vec<Phone>,
    pub question: bool,
    /// For a natural voice: the sentence in IPA (`ipa.rs`), with its punctuation (empty
    /// without a pronouncing dictionary).
    pub ipa: String,
}

/// Abbreviations that end in a full stop without ending the sentence.
const NO_END: &[&str] = &[
    "mr", "mrs", "ms", "dr", "st", "jr", "sr", "vs", "etc", "eg", "ie", "no", "mt", "prof", "gen", "col", "capt", "lt", "sgt", "rev", "hon", "gov", "inc", "ltd", "co", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec", "fig", "vol", "ch", "p", "pp", "approx", "dept", "ave", "rd", "blvd",
];

/// Split text into sentences: at . ! ? (not after an abbreviation or an initial) and at line
/// breaks; a very long one at ; : or commas.
pub fn sentences(text: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut cur = String::new();
    let mut start = 0;
    let offsets: Vec<usize> = text.char_indices().map(|(k, _)| k).collect();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' || c == '\r' {
            push_sentence(&mut out, &mut cur, start);
            i += 1;
            continue;
        }
        if cur.trim().is_empty() {
            cur.clear();
            start = offsets[i];
        }
        cur.push(c);
        if matches!(c, '.' | '!' | '?') {
            // Closing quotes and brackets stay with the sentence.
            while i + 1 < chars.len() && matches!(chars[i + 1], '"' | '\'' | ')' | ']' | '\u{201D}' | '\u{2019}' | '.' | '!' | '?') {
                i += 1;
                cur.push(chars[i]);
            }
            let next = chars.get(i + 1).copied();
            let ends = match next {
                None => true,
                Some(n) if n.is_whitespace() => {
                    let word: String = cur.trim_end_matches(|ch: char| !ch.is_alphanumeric()).chars().rev().take_while(|ch| ch.is_alphanumeric()).collect::<String>().chars().rev().collect();
                    let lw = word.to_lowercase();
                    let initial = word.chars().count() == 1 && word.chars().all(|ch| ch.is_uppercase());
                    // A decimal point or a number before the stop doesn't stop "No. 5".
                    !(c == '.' && (NO_END.contains(&lw.as_str()) || initial))
                }
                _ => false,
            };
            if ends {
                push_sentence(&mut out, &mut cur, start);
            }
        }
        i += 1;
    }
    push_sentence(&mut out, &mut cur, start);
    // Very long sentences: split at ; : and then commas, so the reading keeps moving.
    let mut short = Vec::new();
    for (at, s) in out {
        let mut parts = Vec::new();
        split_long(&s, &mut parts);
        let mut from = 0;
        for p in parts {
            let k = s[from..].find(p.as_str()).map(|k| from + k).unwrap_or(from);
            from = k + p.len();
            short.push((at + k, p));
        }
    }
    short
}

fn push_sentence(out: &mut Vec<(usize, String)>, cur: &mut String, start: usize) {
    let lead = cur.len() - cur.trim_start().len();
    let t = cur.trim();
    if t.chars().any(|c| c.is_alphanumeric()) {
        out.push((start + lead, t.to_string()));
    }
    cur.clear();
}

fn split_long(s: &str, out: &mut Vec<String>) {
    let words = s.split_whitespace().count();
    if words <= 40 {
        out.push(s.to_string());
        return;
    }
    for seps in [&[';', ':'][..], &[','][..]] {
        // The split point nearest the middle.
        let mid = s.len() / 2;
        let best = s.char_indices().filter(|(_, c)| seps.contains(c)).map(|(i, _)| i).min_by_key(|&i| (i as isize - mid as isize).abs());
        if let Some(i) = best {
            let (a, b) = s.split_at(i + 1);
            if a.split_whitespace().count() >= 5 && b.split_whitespace().count() >= 5 {
                split_long(a.trim(), out);
                split_long(b.trim(), out);
                return;
            }
        }
    }
    out.push(s.to_string());
}

/// A token: a word to say, or a pause.
enum Tok {
    Word { text: String, spell: bool },
    /// Silence (milliseconds) and the punctuation that asked for it.
    Pause(u16, char),
}

/// The sentence's words as said (numbers and abbreviations written out).
fn tokens(s: &str) -> Vec<Tok> {
    let mut raw: Vec<String> = Vec::new();
    // Split into words and single punctuation marks; "3.5", "1,000", "don't", "e.g." and
    // "U.S." stay whole.
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_alphanumeric() || (c == '$' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let mut w = String::new();
            w.push(c);
            i += 1;
            while i < chars.len() {
                let d = chars[i];
                let next_alnum = chars.get(i + 1).is_some_and(|n| n.is_alphanumeric());
                if d.is_alphanumeric() || (matches!(d, '\'' | '\u{2019}') && next_alnum) || (matches!(d, '.' | ',' | ':') && next_alnum && w.chars().last().is_some_and(|l| l.is_ascii_digit()) && chars[i + 1].is_ascii_digit()) {
                    w.push(if d == '\u{2019}' { '\'' } else { d });
                    i += 1;
                } else if d == '.' && next_alnum && w.chars().count() == 1 && w.chars().all(char::is_alphabetic) {
                    // e.g. / U.S.
                    w.push(d);
                    i += 1;
                } else if d == '.' && w.contains('.') && !next_alnum {
                    w.push(d);
                    i += 1;
                    break;
                } else if d == '%' {
                    w.push(d);
                    i += 1;
                    break;
                } else {
                    break;
                }
            }
            raw.push(w);
        } else {
            raw.push(c.to_string());
            i += 1;
        }
    }
    let letters: Vec<char> = s.chars().filter(|c| c.is_alphabetic()).collect();
    let shouting = letters.len() > 8 && letters.iter().filter(|c| c.is_uppercase()).count() * 10 > letters.len() * 7;
    let mut out = Vec::new();
    let say = |out: &mut Vec<Tok>, w: &str| out.push(Tok::Word { text: w.to_string(), spell: false });
    for (k, w) in raw.iter().enumerate() {
        let prev = if k > 0 { raw[k - 1].as_str() } else { "" };
        let next = raw.get(k + 1).map(|s| s.as_str()).unwrap_or("");
        let lw = w.to_lowercase();
        let first = w.chars().next().unwrap_or(' ');
        if !first.is_alphanumeric() && first != '$' {
            match first {
                ',' | ';' | ':' => out.push(Tok::Pause(if first == ',' { 160 } else { 260 }, first)),
                '\u{2014}' | '\u{2013}' | '-' => out.push(Tok::Pause(200, ',')),
                '(' | ')' => out.push(Tok::Pause(120, ',')),
                '&' => say(&mut out, "and"),
                '+' => say(&mut out, "plus"),
                '=' => say(&mut out, "equals"),
                '@' => say(&mut out, "at"),
                '#' => say(&mut out, "number"),
                _ => {}
            }
            continue;
        }
        if first == '$' || first.is_ascii_digit() {
            number_words(w, prev, next, &mut out);
            continue;
        }
        let bare = lw.trim_end_matches('.').replace('.', "");
        // A Roman numeral alone (a chapter's heading, "IV") is a number.
        if raw.iter().filter(|t| t.chars().any(char::is_alphanumeric)).count() == 1 && w.len() > 1 && w.chars().all(|c| "IVXLCDM".contains(c)) {
            if let Some(n) = words::roman(w) {
                let mut v = Vec::new();
                words::number(n, &mut v);
                for x in v {
                    say(&mut out, &x);
                }
                continue;
            }
        }
        // The word after (past the abbreviation's full stop).
        let after = if next == "." { raw.get(k + 2).map(|s| s.as_str()).unwrap_or("") } else { next };
        match bare.as_str() {
            "dr" => say(&mut out, if after.chars().next().is_some_and(|c| c.is_uppercase()) { "doctor" } else { "drive" }),
            "st" => say(&mut out, if after.chars().next().is_some_and(|c| c.is_uppercase()) { "saint" } else { "street" }),
            "eg" if lw.contains('.') => {
                say(&mut out, "for");
                say(&mut out, "example");
            }
            "ie" if lw.contains('.') => {
                say(&mut out, "that");
                say(&mut out, "is");
            }
            "etc" => {
                say(&mut out, "et");
                say(&mut out, "cetera");
            }
            "vs" => say(&mut out, "versus"),
            "jr" => say(&mut out, "junior"),
            "sr" => say(&mut out, "senior"),
            "prof" => say(&mut out, "professor"),
            "no" if lw.ends_with('.') && next.chars().next().is_some_and(|c| c.is_ascii_digit()) => say(&mut out, "number"),
            "mt" => say(&mut out, "mount"),
            "ft" if lw.ends_with('.') => say(&mut out, "feet"),
            _ => {
                // Roman numerals after Chapter, Book, Part, Volume, Act or Scene.
                let pl = prev.to_lowercase();
                if matches!(pl.as_str(), "chapter" | "book" | "part" | "volume" | "act" | "scene" | "section") && w.chars().all(|c| "IVXLCDM".contains(c)) {
                    if let Some(n) = words::roman(w) {
                        let mut v = Vec::new();
                        words::number(n, &mut v);
                        for x in v {
                            say(&mut out, &x);
                        }
                        continue;
                    }
                }
                // Acronyms (USA, BBC) are spelled; words in a shouted heading aren't.
                let caps = w.chars().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase());
                let n = w.chars().filter(|c| c.is_alphabetic()).count();
                let no_vowel = !lw.chars().any(|c| "aeiouy".contains(c));
                let spell = (caps && !shouting && (2..=4).contains(&n) && words::lookup(&bare).is_none()) || (no_vowel && n <= 5 && words::lookup(&bare).is_none());
                // Hyphenated or dotted: each part on its own.
                if bare.contains('-') {
                    for part in bare.split('-').filter(|p| !p.is_empty()) {
                        say(&mut out, part);
                    }
                } else {
                    out.push(Tok::Word { text: bare, spell });
                }
            }
        }
    }
    out
}

/// A number token ("42", "3.5", "1,000", "$5.50", "50%", "1st", "3:30", "1984").
fn number_words(w: &str, prev: &str, next: &str, out: &mut Vec<Tok>) {
    let mut v: Vec<String> = Vec::new();
    let money = w.starts_with('$');
    let w = w.trim_start_matches('$');
    let percent = w.ends_with('%');
    let w = w.trim_end_matches('%').trim_end_matches('.');
    let lw = w.to_lowercase();
    let digits: String = lw.chars().take_while(|c| c.is_ascii_digit() || *c == ',').filter(|c| *c != ',').collect();
    let rest = &lw[lw.char_indices().find(|(_, c)| !(c.is_ascii_digit() || *c == ',')).map(|(i, _)| i).unwrap_or(lw.len())..];
    let n: u64 = digits.parse().unwrap_or(0);
    if let Some(min) = rest.strip_prefix(':') {
        // A time: 3:30 "three thirty", 3:05 "three oh five", 3:00 "three o'clock".
        words::number(n, &mut v);
        let m: u64 = min.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0);
        if m == 0 {
            v.push("oclock".to_string());
        } else if m < 10 {
            v.push("oh".to_string());
            words::number(m, &mut v);
        } else {
            words::number(m, &mut v);
        }
    } else if matches!(rest, "st" | "nd" | "rd" | "th") {
        words::ordinal(n, &mut v);
    } else if let Some(frac) = rest.strip_prefix('.') {
        if money {
            words::number(n, &mut v);
            v.push(if n == 1 { "dollar" } else { "dollars" }.to_string());
            let c: u64 = frac.chars().take(2).collect::<String>().parse().unwrap_or(0);
            if c > 0 {
                v.push("and".to_string());
                words::number(c, &mut v);
                v.push(if c == 1 { "cent" } else { "cents" }.to_string());
            }
        } else {
            words::number(n, &mut v);
            v.push("point".to_string());
            for d in frac.chars().filter(|c| c.is_ascii_digit()) {
                words::number(d as u64 - '0' as u64, &mut v);
            }
        }
    } else {
        let yearish = digits.len() == 4 && !lw.contains(',') && (1100..2100).contains(&n) && !money && !percent && !next.starts_with('%');
        if yearish {
            words::year(n, &mut v);
        } else if digits.len() > 15 {
            for d in digits.chars() {
                words::number(d as u64 - '0' as u64, &mut v);
            }
        } else {
            words::number(n, &mut v);
        }
        if money {
            v.push(if n == 1 { "dollar" } else { "dollars" }.to_string());
        }
        // "10am", "5pm", "3kg": the letters after it.
        if !rest.is_empty() && rest.chars().all(|c| c.is_alphabetic()) {
            match rest {
                "am" | "pm" => {
                    v.push(rest[..1].to_string());
                    v.push("m".to_string());
                }
                _ => v.push(rest.to_string()),
            }
        }
    }
    let _ = prev;
    if percent {
        v.push("percent".to_string());
    }
    for x in v {
        let spell = x.len() == 1 && x != "a";
        out.push(Tok::Word { text: x, spell });
    }
}

/// Sound codes ("DHAX", with '1' marking a stress) into phones.
pub fn parse_codes(code: &str, out: &mut Vec<(u8, bool)>) {
    parse(code, out)
}

fn parse(code: &str, out: &mut Vec<(u8, bool)>) {
    let b = code.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'1' {
            if let Some(last) = out.last_mut() {
                last.1 = true;
            }
            i += 1;
            continue;
        }
        let two = if i + 1 < b.len() { &code[i..i + 2] } else { "" };
        if let Some(p) = super::synth::find(two).filter(|_| two.len() == 2 && b[i].is_ascii_uppercase()) {
            out.push((p, false));
            i += 2;
        } else if let Some(p) = super::synth::find(&code[i..i + 1]) {
            out.push((p, false));
            i += 1;
        } else {
            i += 1;
        }
    }
}

/// A word's sounds with its stress.
fn word_phones(w: &str, spell: bool) -> Vec<(u8, bool)> {
    let mut ph = Vec::new();
    if spell {
        for c in w.chars().filter(|c| c.is_alphabetic()) {
            parse(words::letter(c), &mut ph);
        }
        return ph;
    }
    let explicit;
    match words::lookup(w) {
        Some(code) => {
            explicit = code.contains('1');
            parse(code, &mut ph);
        }
        None => {
            explicit = false;
            let code = super::rules::translate(w);
            parse(&code, &mut ph);
        }
    }
    // A doubled consonant ("kitten") is said once.
    ph.dedup_by(|b, a| a.0 == b.0 && !super::synth::is_vowel(a.0));
    if explicit || words::unstressed(w) {
        return ph;
    }
    let vowels: Vec<usize> = (0..ph.len()).filter(|&i| super::synth::is_vowel(ph[i].0)).collect();
    if vowels.is_empty() {
        return ph;
    }
    let schwa = super::synth::find("AX").unwrap_or(0);
    let pick = if vowels.len() == 1 {
        vowels[0]
    } else if (w.ends_with("tion") || w.ends_with("sion") || w.ends_with("cian") || w.ends_with("cious") || w.ends_with("tious") || w.ends_with("ic")) && vowels.len() >= 2 {
        vowels[vowels.len() - 2]
    } else if (w.ends_with("ity") || w.ends_with("ical") || w.ends_with("ically")) && vowels.len() >= 3 {
        vowels[vowels.len() - 3]
    } else if ph[vowels[0]].0 == schwa {
        vowels[1]
    } else {
        vowels[0]
    };
    ph[pick].1 = true;
    ph
}

/// Text into sentences of sounds, ready to synthesize.
#[allow(dead_code)]
pub fn prepare(text: &str) -> Vec<Sentence> {
    prepare_with(text, None)
}

/// The same, and with a pronouncing dictionary each sentence in IPA too (for a natural
/// voice).
pub fn prepare_with(text: &str, lex: Option<&super::ipa::Lexicon>) -> Vec<Sentence> {
    let mut out = Vec::new();
    for (start, s) in sentences(text) {
        let end = s.trim_end_matches(|c: char| c == '"' || c == '\'' || c == ')' || c == '\u{201D}' || c.is_whitespace());
        let question = end.ends_with('?');
        let mut phones: Vec<Phone> = Vec::new();
        let mut ipa = String::new();
        for t in tokens(&s) {
            match t {
                Tok::Pause(ms, c) => {
                    if let Some(last) = phones.last_mut() {
                        last.pause = last.pause.max(ms);
                    }
                    if lex.is_some() && !ipa.is_empty() && !ipa.ends_with([',', ';', ':']) {
                        ipa.push(c);
                    }
                }
                Tok::Word { text, spell } => {
                    if let Some(l) = lex {
                        let w = super::ipa::word(l, &text, spell);
                        if !w.is_empty() {
                            if !ipa.is_empty() {
                                ipa.push(' ');
                            }
                            ipa.push_str(&w);
                        }
                    }
                    let ph = word_phones(&text, spell);
                    for (k, (p, stress)) in ph.into_iter().enumerate() {
                        phones.push(Phone { p, stress, word_start: k == 0, pause: 0 });
                    }
                }
            }
        }
        if lex.is_some() && !ipa.is_empty() {
            ipa = String::from(ipa.trim_end_matches([',', ';', ':']));
            ipa.push(if question { '?' } else if end.ends_with('!') { '!' } else { '.' });
        }
        if !phones.is_empty() {
            out.push(Sentence { text: s, start, phones, question, ipa });
        }
    }
    out
}
