//! Where a word may be broken with a hyphen at the end of a line: Liang's algorithm (TeX,
//! 1983) with the American English patterns TeX uses (`assets/hyph/hyph-en-us.tex`, Gerard
//! Kuiken's set built on Knuth's: 4,938 patterns and their exceptions). Each pattern is a
//! piece of a word with numbers between its letters; every pattern found in the word puts
//! its numbers in place, the largest wins, and an odd number means a hyphen may go there.
//! At least two letters stay before a hyphen and three after it, as TeX does. "hy-phen-ation",
//! "pa-ra-graph", "al-go-rithm".
//!
//! Only `core` and `alloc`; the patterns are read once, when first needed.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

const SOURCE: &str = include_str!("../../assets/hyph/hyph-en-us.tex");

pub struct Patterns {
    /// Letters to the numbers between and around them (one more than the letters).
    pats: BTreeMap<Vec<u8>, Vec<u8>>,
    /// Whole words hyphenated by hand: the letters to the places a hyphen may go.
    exceptions: BTreeMap<Vec<u8>, Vec<usize>>,
    longest: usize,
}

impl Patterns {
    /// Read TeX's `\patterns{...}` and `\hyphenation{...}` (comments after %).
    pub fn parse(tex: &str) -> Patterns {
        let mut text = String::new();
        for line in tex.lines() {
            text.push_str(line.split('%').next().unwrap_or(""));
            text.push('\n');
        }
        let block = |name: &str| -> Vec<String> {
            let Some(a) = text.find(name) else { return Vec::new() };
            let body = &text[a + name.len()..];
            let end = body.find('}').unwrap_or(body.len());
            body[..end].split_whitespace().map(String::from).collect()
        };
        let mut pats = BTreeMap::new();
        let mut longest = 0;
        for p in block("\\patterns{") {
            let mut letters = Vec::new();
            let mut nums = vec![0u8];
            for b in p.bytes() {
                if b.is_ascii_digit() {
                    *nums.last_mut().unwrap() = b - b'0';
                } else {
                    letters.push(b);
                    nums.push(0);
                }
            }
            longest = longest.max(letters.len());
            pats.insert(letters, nums);
        }
        let mut exceptions = BTreeMap::new();
        for w in block("\\hyphenation{") {
            let mut letters = Vec::new();
            let mut at = Vec::new();
            for b in w.bytes() {
                if b == b'-' {
                    at.push(letters.len());
                } else {
                    letters.push(b);
                }
            }
            exceptions.insert(letters, at);
        }
        Patterns { pats, exceptions, longest }
    }

    /// TeX's American English patterns (read the first time they're wanted, by whichever
    /// core asks first).
    pub fn english() -> &'static Patterns {
        use core::sync::atomic::{AtomicPtr, Ordering::{AcqRel, Acquire}};
        static READ: AtomicPtr<Patterns> = AtomicPtr::new(core::ptr::null_mut());
        let p = READ.load(Acquire);
        if !p.is_null() {
            return unsafe { &*p };
        }
        let new = alloc::boxed::Box::into_raw(alloc::boxed::Box::new(Patterns::parse(SOURCE)));
        match READ.compare_exchange(core::ptr::null_mut(), new, AcqRel, Acquire) {
            Ok(_) => unsafe { &*new },
            Err(first) => {
                drop(unsafe { alloc::boxed::Box::from_raw(new) });
                unsafe { &*first }
            }
        }
    }

    /// The places in `word` (letter counts from its start) where a hyphen may go; a word with
    /// anything but letters a-z (any case), or shorter than five, has none.
    pub fn points(&self, word: &str) -> Vec<usize> {
        let n = word.len();
        if n < 5 || !word.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Vec::new();
        }
        let lower: Vec<u8> = word.bytes().map(|b| b.to_ascii_lowercase()).collect();
        if let Some(at) = self.exceptions.get(&lower) {
            return at.clone();
        }
        let mut w = Vec::with_capacity(n + 2);
        w.push(b'.');
        w.extend_from_slice(&lower);
        w.push(b'.');
        let mut best = vec![0u8; w.len() + 1];
        for i in 0..w.len() {
            for j in i + 1..=(i + self.longest).min(w.len()) {
                if let Some(nums) = self.pats.get(&w[i..j]) {
                    for (k, &v) in nums.iter().enumerate() {
                        if v > best[i + k] {
                            best[i + k] = v;
                        }
                    }
                }
            }
        }
        // best[k] is between w[k-1] and w[k]; w has a dot first, so a hyphen after `p`
        // letters of the word is best[p + 1]. Two letters at least before, three after.
        (2..=n - 3).filter(|&p| best[p + 1] % 2 == 1).collect()
    }
}

/// The places a word may be hyphenated (TeX's American English patterns).
pub fn points(word: &str) -> Vec<usize> {
    Patterns::english().points(word)
}
