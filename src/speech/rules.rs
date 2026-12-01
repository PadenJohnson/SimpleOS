//! English spelling to sounds: the letter-to-sound rules of Elovitz, Johnson, McHugh and Shore
//! ("Automatic translation of English text to phonetics by means of letter-to-sound rules",
//! Naval Research Laboratory report 7948, 1976, a US Government work), as they were laid out
//! for programs by John A. Wasser (1985), and a list of common words the rules get wrong.
//!
//! A rule is (left context, letters, right context, sounds). The letters must come next in
//! the word, and the contexts must match on either side. In the contexts:
//!   ' '  not a letter (the word's start or end)      '#'  one or more vowels
//!   ':'  zero or more consonants                      '^'  one consonant
//!   '.'  one of B D V G J L M N R W Z (voiced)        '+'  one of E I Y (front vowels)
//!   '%'  a suffix: ER E ES ED ING ELY                 '&'  a sibilant: S C G Z X J CH SH
//!   '@'  one of T S R D L Z N J TH CH SH (makes U a plain "oo")
//! "Anything" is an empty context, "Nothing" a single ' '.
//!
//! Sounds are written as in the report: IY IH EH AE AA AH AO UH AX ER EY AY OY AW OW UW for
//! vowels, p b t d k g f v s z m n l w y r h j (as in "jam") and TH DH SH ZH NG CH WH.

const A: &str = "";
const N: &str = " ";

type Rule = (&'static str, &'static str, &'static str, &'static str);

static RULES_A: &[Rule] = &[
    (A, "A", N, "AX"),
    (N, "ARE", N, "AAr"),
    (N, "AR", "O", "AXr"),
    (A, "AR", "#", "EHr"),
    ("^", "AS", "#", "EYs"),
    (A, "A", "WA", "AX"),
    (A, "AW", A, "AO"),
    (" :", "ANY", A, "EHnIY"),
    (A, "A", "^+#", "EY"),
    ("#:", "ALLY", A, "AXlIY"),
    (N, "AL", "#", "AXl"),
    (A, "AGAIN", A, "AXgEHn"),
    ("#:", "AG", "E", "IHj"),
    (A, "A", "^+:#", "AE"),
    (" :", "A", "^+ ", "EY"),
    (A, "A", "^%", "EY"),
    (N, "ARR", A, "AXr"),
    (A, "ARR", A, "AEr"),
    (" :", "AR", N, "AAr"),
    (A, "AR", N, "ER"),
    (A, "AR", A, "AAr"),
    (A, "AIR", A, "EHr"),
    (A, "AI", A, "EY"),
    (A, "AY", A, "EY"),
    (A, "AU", A, "AO"),
    ("#:", "AL", N, "AXl"),
    ("#:", "ALS", N, "AXlz"),
    (A, "ALK", A, "AOk"),
    (A, "AL", "^", "AOl"),
    (" :", "ABLE", A, "EYbAXl"),
    (A, "ABLE", A, "AXbAXl"),
    (A, "ANG", "+", "EYnj"),
    (A, "A", A, "AE"),
];

static RULES_B: &[Rule] = &[
    (N, "BE", "^#", "bIH"),
    (A, "BEING", A, "bIYIHNG"),
    (N, "BOTH", N, "bOWTH"),
    (N, "BUS", "#", "bIHz"),
    (A, "BUIL", A, "bIHl"),
    (A, "B", A, "b"),
];

static RULES_C: &[Rule] = &[
    (N, "CH", "^", "k"),
    ("^E", "CH", A, "k"),
    (A, "CH", A, "CH"),
    (" S", "CI", "#", "sAY"),
    (A, "CI", "A", "SH"),
    (A, "CI", "O", "SH"),
    (A, "CI", "EN", "SH"),
    (A, "C", "+", "s"),
    (A, "CK", A, "k"),
    (A, "COM", "%", "kAHm"),
    (A, "C", A, "k"),
];

static RULES_D: &[Rule] = &[
    ("#:", "DED", N, "dIHd"),
    (".E", "D", N, "d"),
    ("#:^E", "D", N, "t"),
    (N, "DE", "^#", "dIH"),
    (N, "DO", N, "dUW"),
    (N, "DOES", A, "dAHz"),
    (N, "DOING", A, "dUWIHNG"),
    (N, "DOW", A, "dAW"),
    (A, "DU", "A", "jUW"),
    (A, "D", A, "d"),
];

static RULES_E: &[Rule] = &[
    ("#:", "E", N, ""),
    ("'^:", "E", N, ""),
    (" :", "E", N, "IY"),
    ("#", "ED", N, "d"),
    ("#:", "E", "D ", ""),
    (A, "EV", "ER", "EHv"),
    (A, "E", "^%", "IY"),
    (A, "ERI", "#", "IYrIY"),
    (A, "ERI", A, "EHrIH"),
    ("#:", "ER", "#", "ER"),
    (A, "ER", "#", "EHr"),
    (A, "ER", A, "ER"),
    (N, "EVEN", A, "IYvEHn"),
    ("#:", "E", "W", ""),
    ("@", "EW", A, "UW"),
    (A, "EW", A, "yUW"),
    (A, "E", "O", "IY"),
    ("#:&", "ES", N, "IHz"),
    ("#:", "E", "S ", ""),
    ("#:", "ELY", N, "lIY"),
    ("#:", "EMENT", A, "mEHnt"),
    (A, "EFUL", A, "fUHl"),
    (A, "EE", A, "IY"),
    (A, "EARN", A, "ERn"),
    (N, "EAR", "^", "ER"),
    (A, "EAD", A, "EHd"),
    ("#:", "EA", N, "IYAX"),
    (A, "EA", "SU", "EH"),
    (A, "EA", A, "IY"),
    (A, "EIGH", A, "EY"),
    (A, "EI", A, "IY"),
    (N, "EYE", A, "AY"),
    (A, "EY", A, "IY"),
    (A, "EU", A, "yUW"),
    (A, "E", A, "EH"),
];

static RULES_F: &[Rule] = &[(A, "FUL", A, "fUHl"), (A, "F", A, "f")];

static RULES_G: &[Rule] = &[
    (A, "GIV", A, "gIHv"),
    (N, "G", "I^", "g"),
    (A, "GE", "T", "gEH"),
    ("SU", "GGES", A, "gjEHs"),
    (A, "GG", A, "g"),
    (" B#", "G", A, "g"),
    (A, "G", "+", "j"),
    (A, "GREAT", A, "grEYt"),
    ("#", "GH", A, ""),
    (A, "G", A, "g"),
];

static RULES_H: &[Rule] = &[
    (N, "HAV", A, "hAEv"),
    (N, "HERE", A, "hIYr"),
    (N, "HOUR", A, "AWER"),
    (A, "HOW", A, "hAW"),
    (A, "H", "#", "h"),
    (A, "H", A, ""),
];

static RULES_I: &[Rule] = &[
    (N, "IN", A, "IHn"),
    (N, "I", N, "AY"),
    (A, "IN", "D", "AYn"),
    (A, "IER", A, "IYER"),
    ("#:R", "IED", A, "IYd"),
    (A, "IED", N, "AYd"),
    (A, "IEN", A, "IYEHn"),
    (A, "IE", "T", "AYEH"),
    (" :", "I", "%", "AY"),
    (A, "I", "%", "IY"),
    (A, "IE", A, "IY"),
    (A, "I", "^+:#", "IH"),
    (A, "IR", "#", "AYr"),
    (A, "IZ", "%", "AYz"),
    (A, "IS", "%", "AYz"),
    (A, "I", "D%", "AY"),
    ("+^", "I", "^+", "IH"),
    (A, "I", "T%", "AY"),
    ("#:^", "I", "^+", "IH"),
    (A, "I", "^+", "AY"),
    (A, "IR", A, "ER"),
    (A, "IGH", A, "AY"),
    (A, "ILD", A, "AYld"),
    (A, "IGN", N, "AYn"),
    (A, "IGN", "^", "AYn"),
    (A, "IGN", "%", "AYn"),
    (A, "IQUE", A, "IYk"),
    (A, "I", A, "IH"),
];

static RULES_J: &[Rule] = &[(A, "J", A, "j")];

static RULES_K: &[Rule] = &[(N, "K", "N", ""), (A, "K", A, "k")];

static RULES_L: &[Rule] = &[
    (A, "LO", "C#", "lOW"),
    ("L", "L", A, ""),
    ("#:^", "L", "%", "AXl"),
    (A, "LEAD", A, "lIYd"),
    (A, "L", A, "l"),
];

static RULES_M: &[Rule] = &[(A, "MOV", A, "mUWv"), (A, "M", A, "m")];

static RULES_N: &[Rule] = &[
    ("E", "NG", "+", "nj"),
    (A, "NG", "R", "NGg"),
    (A, "NG", "#", "NGg"),
    (A, "NGL", "%", "NGgAXl"),
    (A, "NG", A, "NG"),
    (A, "NK", A, "NGk"),
    (N, "NOW", N, "nAW"),
    (A, "N", A, "n"),
];

static RULES_O: &[Rule] = &[
    (A, "OF", N, "AXv"),
    (A, "OROUGH", A, "EROW"),
    ("#:", "OR", N, "ER"),
    ("#:", "ORS", N, "ERz"),
    (A, "OR", A, "AOr"),
    (N, "ONE", A, "wAHn"),
    (A, "OW", A, "OW"),
    (N, "OVER", A, "OWvER"),
    (A, "OV", A, "AHv"),
    (A, "O", "^%", "OW"),
    (A, "O", "^EN", "OW"),
    (A, "O", "^I#", "OW"),
    (A, "OL", "D", "OWl"),
    (A, "OUGHT", A, "AOt"),
    (A, "OUGH", A, "AHf"),
    (N, "OU", A, "AW"),
    ("H", "OU", "S#", "AW"),
    (A, "OUS", A, "AXs"),
    (A, "OUR", A, "AOr"),
    (A, "OULD", A, "UHd"),
    ("^", "OU", "^L", "AH"),
    (A, "OUP", A, "UWp"),
    (A, "OU", A, "AW"),
    (A, "OY", A, "OY"),
    (A, "OING", A, "OWIHNG"),
    (A, "OI", A, "OY"),
    (A, "OOR", A, "AOr"),
    (A, "OOK", A, "UHk"),
    (A, "OOD", A, "UHd"),
    (A, "OO", A, "UW"),
    (A, "O", "E", "OW"),
    (A, "O", N, "OW"),
    (A, "OA", A, "OW"),
    (N, "ONLY", A, "OWnlIY"),
    (N, "ONCE", A, "wAHns"),
    (A, "ON'T", A, "OWnt"),
    ("C", "O", "N", "AA"),
    (A, "O", "NG", "AO"),
    (" :^", "O", "N", "AH"),
    ("I", "ON", A, "AXn"),
    ("#:", "ON", N, "AXn"),
    ("#^", "ON", A, "AXn"),
    (A, "O", "ST ", "OW"),
    (A, "OF", "^", "AOf"),
    (A, "OTHER", A, "AHDHER"),
    (A, "OSS", N, "AOs"),
    ("#:^", "OM", A, "AHm"),
    (A, "O", A, "AA"),
];

static RULES_P: &[Rule] = &[
    (A, "PH", A, "f"),
    (A, "PEOP", A, "pIYp"),
    (A, "POW", A, "pAW"),
    (A, "PUT", N, "pUHt"),
    (A, "P", A, "p"),
];

static RULES_Q: &[Rule] = &[(A, "QUAR", A, "kwAOr"), (A, "QU", A, "kw"), (A, "Q", A, "k")];

static RULES_R: &[Rule] = &[(N, "RE", "^#", "rIY"), (A, "R", A, "r")];

static RULES_S: &[Rule] = &[
    (A, "SH", A, "SH"),
    ("#", "SION", A, "ZHAXn"),
    (A, "SOME", A, "sAHm"),
    ("#", "SUR", "#", "ZHER"),
    (A, "SUR", "#", "SHER"),
    ("#", "SU", "#", "ZHUW"),
    ("#", "SSU", "#", "SHUW"),
    ("#", "SED", N, "zd"),
    ("#", "S", "#", "z"),
    (A, "SAID", A, "sEHd"),
    ("^", "SION", A, "SHAXn"),
    (A, "S", "S", ""),
    (".", "S", N, "z"),
    ("#:.E", "S", N, "z"),
    ("#:^##", "S", N, "z"),
    ("#:^#", "S", N, "s"),
    ("U", "S", N, "s"),
    (" :#", "S", N, "z"),
    (N, "SCH", A, "sk"),
    (A, "S", "C+", ""),
    ("#", "SM", A, "zm"),
    ("#", "SN", "'", "zAXn"),
    (A, "S", A, "s"),
];

static RULES_T: &[Rule] = &[
    (N, "THE", N, "DHAX"),
    (A, "TO", N, "tUW"),
    (A, "THAT", N, "DHAEt"),
    (N, "THIS", N, "DHIHs"),
    (N, "THEY", A, "DHEY"),
    (N, "THERE", A, "DHEHr"),
    (A, "THER", A, "DHER"),
    (A, "THEIR", A, "DHEHr"),
    (N, "THAN", N, "DHAEn"),
    (N, "THEM", N, "DHEHm"),
    (A, "THESE", N, "DHIYz"),
    (N, "THEN", A, "DHEHn"),
    (A, "THROUGH", A, "THrUW"),
    (A, "THOSE", A, "DHOWz"),
    (A, "THOUGH", N, "DHOW"),
    (N, "THUS", A, "DHAHs"),
    (A, "TH", A, "TH"),
    ("#:", "TED", N, "tIHd"),
    ("S", "TI", "#N", "CH"),
    (A, "TI", "O", "SH"),
    (A, "TI", "A", "SH"),
    (A, "TIEN", A, "SHAXn"),
    (A, "TUR", "#", "CHER"),
    (A, "TU", "A", "CHUW"),
    (N, "TWO", A, "tUW"),
    (A, "T", A, "t"),
];

static RULES_U: &[Rule] = &[
    (N, "UN", "I", "yUWn"),
    (N, "UN", A, "AHn"),
    (N, "UPON", A, "AXpAOn"),
    ("@", "UR", "#", "UHr"),
    (A, "UR", "#", "yUHr"),
    (A, "UR", A, "ER"),
    (A, "U", "^ ", "AH"),
    (A, "U", "^^", "AH"),
    (A, "UY", A, "AY"),
    (" G", "U", "#", ""),
    ("G", "U", "%", ""),
    ("G", "U", "#", "w"),
    ("#N", "U", A, "yUW"),
    ("@", "U", A, "UW"),
    (A, "U", A, "yUW"),
];

static RULES_V: &[Rule] = &[(A, "VIEW", A, "vyUW"), (A, "V", A, "v")];

static RULES_W: &[Rule] = &[
    (N, "WERE", A, "wER"),
    (A, "WA", "S", "wAA"),
    (A, "WA", "T", "wAA"),
    (A, "WHERE", A, "WHEHr"),
    (A, "WHAT", A, "WHAAt"),
    (A, "WHOL", A, "hOWl"),
    (A, "WHO", A, "hUW"),
    (A, "WH", A, "WH"),
    (A, "WAR", A, "wAOr"),
    (A, "WOR", "^", "wER"),
    (A, "WR", A, "r"),
    (A, "W", A, "w"),
];

static RULES_X: &[Rule] = &[(A, "X", A, "ks")];

static RULES_Y: &[Rule] = &[
    (A, "YOUNG", A, "yAHNG"),
    (N, "YOU", A, "yUW"),
    (N, "YES", A, "yEHs"),
    (N, "Y", A, "y"),
    ("#:^", "Y", N, "IY"),
    ("#:^", "Y", "I", "IY"),
    (" :", "Y", N, "AY"),
    (" :", "Y", "#", "AY"),
    (" :", "Y", "^+:#", "IH"),
    (" :", "Y", "^#", "AY"),
    (A, "Y", A, "IH"),
];

static RULES_Z: &[Rule] = &[(A, "Z", A, "z")];

static RULES_APOS: &[Rule] = &[(A, "'S", N, "z"), (A, "'", A, "")];

fn rules_for(c: u8) -> &'static [Rule] {
    match c {
        b'A' => RULES_A,
        b'B' => RULES_B,
        b'C' => RULES_C,
        b'D' => RULES_D,
        b'E' => RULES_E,
        b'F' => RULES_F,
        b'G' => RULES_G,
        b'H' => RULES_H,
        b'I' => RULES_I,
        b'J' => RULES_J,
        b'K' => RULES_K,
        b'L' => RULES_L,
        b'M' => RULES_M,
        b'N' => RULES_N,
        b'O' => RULES_O,
        b'P' => RULES_P,
        b'Q' => RULES_Q,
        b'R' => RULES_R,
        b'S' => RULES_S,
        b'T' => RULES_T,
        b'U' => RULES_U,
        b'V' => RULES_V,
        b'W' => RULES_W,
        b'X' => RULES_X,
        b'Y' => RULES_Y,
        b'Z' => RULES_Z,
        b'\'' => RULES_APOS,
        _ => &[],
    }
}

fn vowel(c: u8) -> bool {
    matches!(c, b'A' | b'E' | b'I' | b'O' | b'U')
}
fn consonant(c: u8) -> bool {
    c.is_ascii_uppercase() && !vowel(c)
}
fn letter(c: u8) -> bool {
    c.is_ascii_uppercase() || c == b'\''
}
fn voiced(c: u8) -> bool {
    matches!(c, b'B' | b'D' | b'V' | b'G' | b'J' | b'L' | b'M' | b'N' | b'R' | b'W' | b'Z')
}

/// The left context `pat` matches the text before `end` (scanning backwards).
fn left_ok(pat: &[u8], t: &[u8], end: usize) -> bool {
    // t[..end] is what's before the letters; the pattern is matched from its end backwards.
    let mut i = end as isize - 1;
    let at = |i: isize| if i >= 0 { t[i as usize] } else { b' ' };
    for &p in pat.iter().rev() {
        match p {
            b' ' => {
                if letter(at(i)) {
                    return false;
                }
                i -= 1;
            }
            b'#' => {
                if !vowel(at(i)) {
                    return false;
                }
                i -= 1;
                while vowel(at(i)) {
                    i -= 1;
                }
            }
            b':' => {
                while consonant(at(i)) {
                    i -= 1;
                }
            }
            b'^' => {
                if !consonant(at(i)) {
                    return false;
                }
                i -= 1;
            }
            b'.' => {
                if !voiced(at(i)) {
                    return false;
                }
                i -= 1;
            }
            b'+' => {
                if !matches!(at(i), b'E' | b'I' | b'Y') {
                    return false;
                }
                i -= 1;
            }
            b'&' => {
                if matches!(at(i), b'S' | b'C' | b'G' | b'Z' | b'X' | b'J') {
                    i -= 1;
                } else if at(i) == b'H' && matches!(at(i - 1), b'C' | b'S') {
                    i -= 2;
                } else {
                    return false;
                }
            }
            b'@' => {
                if matches!(at(i), b'T' | b'S' | b'R' | b'D' | b'L' | b'Z' | b'N' | b'J') {
                    i -= 1;
                } else if at(i) == b'H' && matches!(at(i - 1), b'T' | b'C' | b'S') {
                    i -= 2;
                } else {
                    return false;
                }
            }
            c => {
                if at(i) != c {
                    return false;
                }
                i -= 1;
            }
        }
    }
    true
}

/// The right context `pat` matches the text from `start` on.
fn right_ok(pat: &[u8], t: &[u8], start: usize) -> bool {
    let mut i = start;
    let at = |i: usize| t.get(i).copied().unwrap_or(b' ');
    for &p in pat {
        match p {
            b' ' => {
                if letter(at(i)) {
                    return false;
                }
                i += 1;
            }
            b'#' => {
                if !vowel(at(i)) {
                    return false;
                }
                i += 1;
                while vowel(at(i)) {
                    i += 1;
                }
            }
            b':' => {
                while consonant(at(i)) {
                    i += 1;
                }
            }
            b'^' => {
                if !consonant(at(i)) {
                    return false;
                }
                i += 1;
            }
            b'.' => {
                if !voiced(at(i)) {
                    return false;
                }
                i += 1;
            }
            b'+' => {
                if !matches!(at(i), b'E' | b'I' | b'Y') {
                    return false;
                }
                i += 1;
            }
            b'%' => {
                // ER, E, ES, ED, ING, ELY.
                if at(i) == b'E' {
                    i += 1;
                    if at(i) == b'L' && at(i + 1) == b'Y' {
                        i += 2;
                    } else if matches!(at(i), b'R' | b'S' | b'D') {
                        i += 1;
                    }
                } else if at(i) == b'I' && at(i + 1) == b'N' && at(i + 2) == b'G' {
                    i += 3;
                } else {
                    return false;
                }
            }
            c => {
                if at(i) != c {
                    return false;
                }
                i += 1;
            }
        }
    }
    true
}

/// A word (letters and apostrophes, any case) in the rules' sound codes.
pub fn translate(word: &str) -> alloc::string::String {
    let t: alloc::vec::Vec<u8> = word.bytes().map(|b| b.to_ascii_uppercase()).collect();
    let mut out = alloc::string::String::new();
    let mut i = 0;
    while i < t.len() {
        let mut matched = false;
        for &(left, letters, right, sounds) in rules_for(t[i]) {
            let l = letters.as_bytes();
            if t.len() - i >= l.len() && &t[i..i + l.len()] == l && left_ok(left.as_bytes(), &t, i) && right_ok(right.as_bytes(), &t, i + l.len()) {
                out.push_str(sounds);
                i += l.len();
                matched = true;
                break;
            }
        }
        if !matched {
            i += 1;
        }
    }
    out
}
