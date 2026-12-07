//! Finding what was meant despite a slip of the fingers: "calender" finds the Calendar,
//! "exel" Spreadsheets (known as Excel), "Jonh" John, "wrighter" Writer.
//!
//! The measure is the edit distance with swaps (Damerau-Levenshtein, in its "optimal
//! string alignment" form): how many letters added, missing, changed, or two side by side
//! swapped turn one word into the other. A typed word is near a word if that's small for
//! its length (none for three letters or fewer, where one slip makes another word; one for
//! four to seven; two for longer) against the word or any start of it, so a word still being
//! typed counts ("calan" is near "calendar"), and "ph" is taken as "f" where nothing nearer
//! is found ("fotos"). Each comparison stops as soon as every way
//! through is already too far, so thousands of names are looked through in a moment.
//!
//! Only `core` and `alloc`.

use alloc::vec;
use alloc::vec::Vec;

/// The slips allowed in a typed word of `n` letters.
pub fn allowed(n: usize) -> usize {
    match n {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// The edit distance (with swaps) from `a` to `b`, or, with `prefix`, to the nearest start
/// of `b`; None if it's over `max`.
pub fn distance_chars(a: &[char], b: &[char], max: usize, prefix: bool) -> Option<usize> {
    let (n, m) = (a.len(), b.len());
    if !prefix && n.abs_diff(m) > max {
        return None;
    }
    if n == 0 {
        return Some(if prefix { 0 } else { m });
    }
    // Rows of the table: d[i][j] = distance from a[..i] to b[..j].
    let big = max + 1;
    let mut two_up = vec![big; m + 1];
    let mut up: Vec<usize> = (0..=m).map(|j| j.min(big)).collect();
    let mut row = vec![big; m + 1];
    for i in 1..=n {
        row[0] = i.min(big);
        let mut least = row[0];
        for j in 1..=m {
            let cost = (a[i - 1] != b[j - 1]) as usize;
            let mut v = (up[j - 1] + cost).min(up[j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(two_up[j - 2] + 1);
            }
            row[j] = v.min(big);
            least = least.min(row[j]);
        }
        if least > max {
            return None;
        }
        core::mem::swap(&mut two_up, &mut up);
        core::mem::swap(&mut up, &mut row);
    }
    // (`up` is the last row now.)
    let d = if prefix { *up.iter().min().unwrap_or(&big) } else { up[m] };
    (d <= max).then_some(d)
}

/// The edit distance (with swaps) between two words, or None if over `max`.
pub fn distance(a: &str, b: &str, max: usize) -> Option<usize> {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    distance_chars(&a, &b, max, false)
}

/// How many slips a typed word (small letters) is from the nearest word in `hay` (small
/// letters) or a start of one; None if it's near none.
pub fn near_word(typed: &str, hay: &str) -> Option<usize> {
    let t: Vec<char> = typed.chars().collect();
    let max = allowed(t.len());
    if max == 0 {
        return None;
    }
    let mut best: Option<usize> = None;
    let mut w: Vec<char> = Vec::new();
    for word in hay.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        w.clear();
        w.extend(word.chars());
        // (A start shorter than the typed word by more than the slips allowed can't do.)
        if w.len() + max < t.len() {
            continue;
        }
        if let Some(d) = distance_chars(&t, &w, best.map_or(max, |b| b.saturating_sub(1)), true) {
            // Two slips with a different first letter make too many other words
            // ("calender" and "Blender"): a first letter is seldom the slip.
            if d >= 2 && t.first() != w.first() {
                continue;
            }
            best = Some(d);
            if d == 0 {
                break;
            }
        }
    }
    best
}

/// Spelled as it sounds where English spelling is no help: "ph" as "f" ("fotos" is then a
/// slip from "photos", not two).
fn sounds(s: &str) -> alloc::string::String {
    s.replace("ph", "f")
}

/// Every typed word near a word in `hay`: the slips in all; None if one isn't near any.
pub fn near_all(hay: &str, words: &[impl AsRef<str>]) -> Option<usize> {
    if words.is_empty() {
        return None;
    }
    let mut total = 0;
    let mut heard = None;
    for w in words {
        let w = w.as_ref();
        // A word that's there as it is costs nothing.
        if hay.contains(w) {
            continue;
        }
        total += match near_word(w, hay) {
            Some(d) => d,
            None => {
                let h = heard.get_or_insert_with(|| sounds(hay));
                near_word(&sounds(w), h)?
            }
        };
    }
    Some(total)
}
