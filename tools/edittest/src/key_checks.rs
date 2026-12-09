//! Keyboard layouts: scancodes typed through `keys::Keys` as the editors get them, under a
//! dozen of the layouts, against what those keyboards type.

use crate::drive::Tally;
use crate::keys::{self, Key, Keys};

const SHIFT: u8 = 0x2A;
const CAPS: u8 = 0x3A;
const SPACE: u8 = 0x39;
/// Not scancodes: hold AltGr (the right Alt), let it go.
const ALTGR: u8 = 0xF8;
const NO_ALTGR: u8 = 0xF9;

fn index(name: &str) -> usize {
    keys::layout_names().position(|n| n == name).unwrap_or_else(|| panic!("no layout called {}", name))
}

/// What a row of key presses types (a key is let go before the next, but Shift, Ctrl and
/// AltGr are held until released: give their release codes). Ctrl shortcuts come out as ^c.
fn typed(k: &mut Keys, seq: &[u8]) -> String {
    let mut out = String::new();
    for &sc in seq {
        let got = match sc {
            ALTGR => {
                k.feed(0xE0);
                k.feed(0x38)
            }
            NO_ALTGR => {
                k.feed(0xE0);
                k.feed(0xB8)
            }
            _ => k.feed(sc),
        };
        match got {
            Some(Key::Char(c)) => out.push(c),
            Some(Key::Ctrl(c)) => {
                out.push('^');
                out.push(c)
            }
            _ => {}
        }
    }
    out
}

fn on(layout: &str, seq: &[u8]) -> String {
    keys::set_layouts(index(layout), None);
    typed(&mut Keys::default(), seq)
}

pub fn run(t: &mut Tally) {
    t.area("Keyboard layouts");
    let un = SHIFT | 0x80;
    t.check("US: letters, Shift, Caps Lock for letters only", &on("English (US)", &[0x23, 0x12, 0x26, 0x26, 0x18, SHIFT, 0x02, un, CAPS, 0x1E, 0x02, CAPS]), "hello!A1");
    t.check("German: z and y swapped, ü ö ä ß, ? on Shift", &on("German", &[0x15, 0x2C, 0x1A, 0x27, 0x28, 0x0C, SHIFT, 0x0C, un]), "zyüöäß?");
    t.check("German: AltGr types @ € {", &on("German", &[ALTGR, 0x10, 0x12, 0x08, NO_ALTGR, 0x10]), "@€{q");
    t.check("German: an accent, then its letter (ê é à), with a space the accent", &on("German", &[0x29, 0x12, 0x0D, 0x12, SHIFT, 0x0D, un, 0x1E, 0x0D, SPACE]), "êéà´");
    t.check("German: Caps Lock gives Ö but leaves ß", &on("German", &[CAPS, 0x27, 0x0C, CAPS]), "Öß");
    t.check("German: the number pad's / is still /, the key by Shift is -", &on("German", &[0xE0, 0x35, 0x35]), "/-");
    t.check("French: a and q swapped, digits on Shift, é on 2, m and , moved", &on("French", &[0x10, 0x1E, 0x02, SHIFT, 0x02, un, 0x03, 0x27, 0x32]), "aq&1ém,");
    t.check("French: AltGr 0 is @; circumflex and diaeresis wait for their letter", &on("French", &[ALTGR, 0x0B, NO_ALTGR, 0x1A, 0x12, SHIFT, 0x1A, un, 0x17]), "@êï");
    t.check("Spanish: ñ Ñ, á from the accent key, ¡ and AltGr 2 for @", &on("Spanish", &[0x27, SHIFT, 0x27, un, 0x28, 0x1E, 0x0D, ALTGR, 0x03, NO_ALTGR]), "ñÑá¡@");
    t.check("US international: ' then e is é, \" then u is ü, ~ then n is ñ, ' twice is the accent", &on("English (US intl.)", &[0x28, 0x12, SHIFT, 0x28, un, 0x16, SHIFT, 0x29, un, 0x31, 0x28, 0x28]), "éüñ´");
    t.check("UK: £ on Shift 3, \" on Shift 2, @ by Enter, # and \\ on their own keys", &on("English (UK)", &[SHIFT, 0x04, 0x03, 0x28, un, 0x2B, 0x56]), "£\"@#\\");
    t.check("Polish: AltGr a, x and Shift l", &on("Polish", &[ALTGR, 0x1E, 0x2D, SHIFT, 0x26, un, NO_ALTGR]), "ąźŁ");
    t.check("Greek: letters, the final sigma, tonos and dialytika wait for their vowel", &on("Greek", &[0x1E, 0x11, 0x27, 0x1E, SHIFT, 0x27, un, 0x17]), "αςάϊ");
    t.check("Russian: letters, and Ctrl+C is still the key that says C", &on("Russian", &[0x10, SHIFT, 0x1E, un, 0x1D, 0x2E, 0x9D]), "йФ^c");
    t.check("French: Ctrl+A is the key that says A", &on("French", &[0x1D, 0x10, 0x9D]), "^a");

    // Two layouts, switched as Alt+Shift does.
    keys::set_layouts(index("English (US)"), Some(index("Russian")));
    let mut k = Keys::default();
    let mut both = typed(&mut k, &[0x10]);
    let name = keys::switch_layout();
    both += &typed(&mut k, &[0x10]);
    t.check("two layouts: the switch goes to the second one", name.unwrap_or("none"), "Russian");
    // (The on-screen keyboard's keys type what they're labelled with.)
    both += &typed(&mut k, &[keys::AS_LABELLED, 0x10]);
    keys::switch_layout();
    both += &typed(&mut k, &[0x10]);
    t.check("two layouts: q, then й on the same key, q from the on-screen keyboard, q again", &both, "qйqq");
    keys::set_layouts(index("English (US)"), None);
    t.yes("one layout: nothing to switch to", keys::switch_layout().is_none());

    // The right Alt stays an Alt on a US keyboard (its shortcuts), and is AltGr on a German.
    let mut k = Keys::default();
    typed(&mut k, &[ALTGR]);
    t.yes("US: the right Alt is an Alt", k.alt && !k.altgr);
    keys::set_layouts(index("German"), None);
    let mut k = Keys::default();
    typed(&mut k, &[ALTGR]);
    t.yes("German: the right Alt is AltGr, not Alt", k.altgr && !k.alt);

    // Every layout types the alphabet of its script and the digits somewhere.
    let mut poor = Vec::new();
    for (i, name) in keys::layout_names().enumerate() {
        keys::set_layouts(i, None);
        let mut letters = std::collections::BTreeSet::new();
        let mut digits = std::collections::BTreeSet::new();
        for sc in 0x02..=0x56u8 {
            // (Lithuanian keeps its digits on AltGr: the top row is letters.)
            for (shift, altgr) in [(false, false), (true, false), (false, true), (true, true)] {
                let mut k = Keys::default();
                (k.shift, k.altgr) = (shift, altgr);
                if let Some(Key::Char(c)) = k.feed(sc) {
                    if c.is_alphabetic() {
                        letters.insert(c.to_lowercase().next().unwrap());
                    }
                    if c.is_ascii_digit() {
                        digits.insert(c);
                    }
                }
            }
        }
        if letters.len() < 24 || digits.len() < 10 {
            poor.push(format!("{} ({} letters, {} digits)", name, letters.len(), digits.len()));
        }
    }
    t.check("all 40 layouts type at least 24 letters and the ten digits (with AltGr if need be)", &poor.join("; "), "");
    t.check("how many layouts", &keys::layout_names().count().to_string(), "40");
    keys::set_layouts(0, None);
}
