//! Words the letter-to-sound rules get wrong (common irregular ones, contractions, a few
//! names), the small words that are never stressed, and how letters and numbers are said.

/// Sorted by word (lower case), sounds in the rules' codes; a '1' after a vowel marks the
/// stressed one where the guess (the first full vowel) would be wrong.
pub static LEXICON: &[(&str, &str)] = &[
    ("a", "AX"),
    ("about", "AXbAW1t"),
    ("above", "AXbAH1v"),
    ("across", "AXkrAO1s"),
    ("afraid", "AXfrEY1d"),
    ("again", "AXgEH1n"),
    ("against", "AXgEH1nst"),
    ("ago", "AXgOW1"),
    ("ahead", "AXhEH1d"),
    ("alive", "AXlAY1v"),
    ("allow", "AXlAW1"),
    ("alone", "AXlOW1n"),
    ("along", "AXlAO1NG"),
    ("aloud", "AXlAW1d"),
    ("already", "AOlrEH1dIY"),
    ("also", "AOlsOW"),
    ("although", "AOlDHOW1"),
    ("always", "AOlwEYz"),
    ("among", "AXmAH1NG"),
    ("amount", "AXmAW1nt"),
    ("another", "AXnAH1DHER"),
    ("answer", "AEnsER"),
    ("any", "EHnIY"),
    ("anyone", "EHnIYwAHn"),
    ("anything", "EHnIYTHIHNG"),
    ("apart", "AXpAA1rt"),
    ("appear", "AXpIY1r"),
    ("are", "AAr"),
    ("aren't", "AArAXnt"),
    ("around", "AXrAW1nd"),
    ("asleep", "AXslIY1p"),
    ("aunt", "AEnt"),
    ("awake", "AXwEY1k"),
    ("aware", "AXwEH1r"),
    ("away", "AXwEY1"),
    ("beautiful", "byUWtIHfUHl"),
    ("beauty", "byUWtIY"),
    ("because", "bIHkAH1z"),
    ("been", "bIHn"),
    ("before", "bIHfAO1r"),
    ("began", "bIHgAE1n"),
    ("begin", "bIHgIH1n"),
    ("behind", "bIHhAY1nd"),
    ("believe", "bIHlIY1v"),
    ("below", "bIHlOW1"),
    ("between", "bIHtwIY1n"),
    ("blood", "blAHd"),
    ("both", "bOWTH"),
    ("bread", "brEHd"),
    ("break", "brEYk"),
    ("brother", "brAHDHER"),
    ("brown", "brAWn"),
    ("build", "bIHld"),
    ("built", "bIHlt"),
    ("bury", "bEHrIY"),
    ("busy", "bIHzIY"),
    ("buy", "bAY"),
    ("by", "bAY"),
    ("can't", "kAEnt"),
    ("cannot", "kAEnAAt"),
    ("canoe", "kAXnUW1"),
    ("chapter", "CHAEptER"),
    ("child", "CHAYld"),
    ("children", "CHIHldrEHn"),
    ("choir", "kwAYER"),
    ("climb", "klAYm"),
    ("clown", "klAWn"),
    ("colonel", "kERnAXl"),
    ("color", "kAHlER"),
    ("colour", "kAHlER"),
    ("come", "kAHm"),
    ("comes", "kAHmz"),
    ("coming", "kAHmIHNG"),
    ("computer", "kAXmpyUW1tER"),
    ("cost", "kAOst"),
    ("could", "kUHd"),
    ("couldn't", "kUHdAXnt"),
    ("country", "kAHntrIY"),
    ("cousin", "kAHzAXn"),
    ("cow", "kAW"),
    ("crowd", "krAWd"),
    ("crown", "krAWn"),
    ("daughter", "dAOtER"),
    ("dead", "dEHd"),
    ("death", "dEHTH"),
    ("didn't", "dIHdAXnt"),
    ("do", "dUW"),
    ("document", "dAA1kyUWmEHnt"),
    ("documents", "dAA1kyUWmEHnts"),
    ("does", "dAHz"),
    ("doesn't", "dAHzAXnt"),
    ("don't", "dOWnt"),
    ("done", "dAHn"),
    ("door", "dAOr"),
    ("double", "dAHbAXl"),
    ("down", "dAWn"),
    ("drown", "drAWn"),
    ("early", "ERlIY"),
    ("earth", "ERTH"),
    ("eight", "EYt"),
    ("either", "IYDHER"),
    ("eleven", "IHlEH1vAXn"),
    ("encyclopedia", "EHnsAYklAXpIY1dIYAX"),
    ("enough", "IHnAH1f"),
    ("every", "EHvrIY"),
    ("everyone", "EHvrIYwAHn"),
    ("everything", "EHvrIYTHIHNG"),
    ("eye", "AY"),
    ("eyes", "AYz"),
    ("father", "fAADHER"),
    ("february", "fEHbrUWEHrIY"),
    ("find", "fAYnd"),
    ("five", "fAYv"),
    ("flood", "flAHd"),
    ("floor", "flAOr"),
    ("flower", "flAWER"),
    ("four", "fAOr"),
    ("friend", "frEHnd"),
    ("friends", "frEHndz"),
    ("from", "frAHm"),
    ("front", "frAHnt"),
    ("frost", "frAOst"),
    ("frown", "frAWn"),
    ("full", "fUHl"),
    ("girl", "gERl"),
    ("give", "gIHv"),
    ("gives", "gIHvz"),
    ("gone", "gAOn"),
    ("gown", "gAWn"),
    ("great", "grEYt"),
    ("guess", "gEHs"),
    ("guide", "gAYd"),
    ("half", "hAEf"),
    ("has", "hAEz"),
    ("have", "hAEv"),
    ("he", "hIY"),
    ("he's", "hIYz"),
    ("head", "hEHd"),
    ("heard", "hERd"),
    ("heart", "hAArt"),
    ("heaven", "hEHvAXn"),
    ("heavy", "hEHvIY"),
    ("hello", "hEHlOW1"),
    ("her", "hER"),
    ("here", "hIYr"),
    ("honest", "AAnAXst"),
    ("honor", "AAnER"),
    ("hour", "AWER"),
    ("hours", "AWERz"),
    ("house", "hAWs"),
    ("how", "hAW"),
    ("howl", "hAWl"),
    ("i", "AY"),
    ("i'd", "AYd"),
    ("i'll", "AYl"),
    ("i'm", "AYm"),
    ("i've", "AYv"),
    ("idea", "AYdIY1AX"),
    ("is", "IHz"),
    ("island", "AYlAXnd"),
    ("isn't", "IHzAXnt"),
    ("it's", "IHts"),
    ("journey", "jERnIY"),
    ("key", "kIY"),
    ("kind", "kAYnd"),
    ("knew", "nUW"),
    ("know", "nOW"),
    ("knowledge", "nAAlIHj"),
    ("laugh", "lAEf"),
    ("learn", "lERn"),
    ("let's", "lEHts"),
    ("library", "lAYbrEHrIY"),
    ("listen", "lIHsAXn"),
    ("live", "lIHv"),
    ("lived", "lIHvd"),
    ("lives", "lIHvz"),
    ("lost", "lAOst"),
    ("love", "lAHv"),
    ("machine", "mAXSHIY1n"),
    ("many", "mEHnIY"),
    ("meant", "mEHnt"),
    ("measure", "mEHZHER"),
    ("mind", "mAYnd"),
    ("minute", "mIHnIHt"),
    ("minutes", "mIHnIHts"),
    ("money", "mAHnIY"),
    ("month", "mAHnTH"),
    ("mother", "mAHDHER"),
    ("move", "mUWv"),
    ("mr", "mIHstER"),
    ("mrs", "mIHsIHz"),
    ("ms", "mIHz"),
    ("my", "mAY"),
    ("nine", "nAYn"),
    ("none", "nAHn"),
    ("nothing", "nAHTHIHNG"),
    ("now", "nAW"),
    ("ocean", "OWSHAXn"),
    ("oclock", "AXklAA1k"),
    ("of", "AXv"),
    ("often", "AOfAXn"),
    ("oh", "OW"),
    ("ok", "OWkEY1"),
    ("okay", "OWkEY1"),
    ("old", "OWld"),
    ("once", "wAHns"),
    ("one", "wAHn"),
    ("only", "OWnlIY"),
    ("or", "AOr"),
    ("other", "AHDHER"),
    ("our", "AWER"),
    ("owl", "AWl"),
    ("people", "pIYpAXl"),
    ("percent", "pERsEH1nt"),
    ("photo", "fOWtOW"),
    ("photos", "fOWtOWz"),
    ("pleasure", "plEHZHER"),
    ("power", "pAWER"),
    ("pretty", "prIHtIY"),
    ("pull", "pUHl"),
    ("push", "pUHSH"),
    ("put", "pUHt"),
    ("quiet", "kwAYAXt"),
    ("read", "rIYd"),
    ("reading", "rIYdIHNG"),
    ("reads", "rIYdz"),
    ("ready", "rEHdIY"),
    ("really", "rIYlIY"),
    ("said", "sEHd"),
    ("says", "sEHz"),
    ("school", "skUWl"),
    ("see", "sIY"),
    ("seven", "sEHvAXn"),
    ("she", "SHIY"),
    ("she's", "SHIYz"),
    ("shoe", "SHUW"),
    ("should", "SHUHd"),
    ("shouldn't", "SHUHdAXnt"),
    ("six", "sIHks"),
    ("some", "sAHm"),
    ("someone", "sAHmwAHn"),
    ("something", "sAHmTHIHNG"),
    ("son", "sAHn"),
    ("sorry", "sAArIY"),
    ("south", "sAWTH"),
    ("special", "spEHSHAXl"),
    ("steak", "stEYk"),
    ("sugar", "SHUHgER"),
    ("sure", "SHUHr"),
    ("sword", "sAOrd"),
    ("talk", "tAOk"),
    ("ten", "tEHn"),
    ("than", "DHAEn"),
    ("that's", "DHAEts"),
    ("the", "DHAX"),
    ("their", "DHEHr"),
    ("theos", "THIY1AAs"),
    ("there", "DHEHr"),
    ("there's", "DHEHrz"),
    ("they", "DHEY"),
    ("they're", "DHEHr"),
    ("though", "DHOW"),
    ("thought", "THAOt"),
    ("three", "THrIY"),
    ("through", "THrUW"),
    ("to", "tUW"),
    ("today", "tAXdEY1"),
    ("together", "tAXgEH1DHER"),
    ("tomorrow", "tAXmAA1rOW"),
    ("tongue", "tAHNG"),
    ("touch", "tAHCH"),
    ("tower", "tAWER"),
    ("town", "tAWn"),
    ("treasure", "trEHZHER"),
    ("two", "tUW"),
    ("very", "vEHrIY"),
    ("walk", "wAOk"),
    ("want", "wAAnt"),
    ("was", "wAAz"),
    ("wasn't", "wAAzAXnt"),
    ("water", "wAOtER"),
    ("we", "wIY"),
    ("we're", "wIYr"),
    ("wear", "wEHr"),
    ("wednesday", "wEHnzdEY"),
    ("were", "wER"),
    ("what", "wAHt"),
    ("what's", "wAHts"),
    ("where", "wEHr"),
    ("who", "hUW"),
    ("whole", "hOWl"),
    ("whom", "hUWm"),
    ("whose", "hUWz"),
    ("why", "wAY"),
    ("wikipedia", "wIHkIHpIY1dIYAX"),
    ("wind", "wIHnd"),
    ("woman", "wUHmAXn"),
    ("women", "wIHmIHn"),
    ("won", "wAHn"),
    ("won't", "wOWnt"),
    ("word", "wERd"),
    ("words", "wERdz"),
    ("work", "wERk"),
    ("world", "wERld"),
    ("would", "wUHd"),
    ("wouldn't", "wUHdAXnt"),
    ("you", "yUW"),
    ("you're", "yUHr"),
    ("young", "yAHNG"),
    ("your", "yAOr"),
    ("zero", "zIYrOW"),
];

pub fn lookup(word: &str) -> Option<&'static str> {
    LEXICON.binary_search_by(|(w, _)| (*w).cmp(word)).ok().map(|i| LEXICON[i].1)
}

/// Words said without stress (articles, most prepositions and pronouns, helping verbs).
pub static UNSTRESSED: &[&str] = &[
    "a", "am", "an", "and", "are", "as", "at", "be", "been", "but", "by", "can", "could", "did", "do", "does", "for", "from", "had", "has", "have", "he", "her", "him", "his", "i", "in", "into", "is", "it", "its", "may", "me", "might", "must", "my", "nor", "of", "on", "or", "our", "shall", "she", "should", "so", "than", "that", "the", "their", "them", "they", "to", "us", "was", "we", "were", "will", "with", "would", "you", "your",
];

pub fn unstressed(word: &str) -> bool {
    UNSTRESSED.binary_search(&word).is_ok()
}

/// How a letter is said when spelled out.
pub fn letter(c: char) -> &'static str {
    match c.to_ascii_lowercase() {
        'a' => "EY1",
        'b' => "bIY1",
        'c' => "sIY1",
        'd' => "dIY1",
        'e' => "IY1",
        'f' => "EH1f",
        'g' => "jIY1",
        'h' => "EY1CH",
        'i' => "AY1",
        'j' => "jEY1",
        'k' => "kEY1",
        'l' => "EH1l",
        'm' => "EH1m",
        'n' => "EH1n",
        'o' => "OW1",
        'p' => "pIY1",
        'q' => "kyUW1",
        'r' => "AA1r",
        's' => "EH1s",
        't' => "tIY1",
        'u' => "yUW1",
        'v' => "vIY1",
        'w' => "dAH1bAXlyUW",
        'x' => "EH1ks",
        'y' => "wAY1",
        'z' => "zIY1",
        _ => "",
    }
}

const ONES: [&str; 20] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen"];
const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];

/// A whole number in words ("one hundred and twenty three" without the "and", US style).
pub fn number(n: u64, out: &mut alloc::vec::Vec<alloc::string::String>) {
    use alloc::string::ToString;
    if n < 20 {
        out.push(ONES[n as usize].to_string());
    } else if n < 100 {
        out.push(TENS[(n / 10) as usize].to_string());
        if n % 10 != 0 {
            out.push(ONES[(n % 10) as usize].to_string());
        }
    } else if n < 1000 {
        out.push(ONES[(n / 100) as usize].to_string());
        out.push("hundred".to_string());
        if n % 100 != 0 {
            number(n % 100, out);
        }
    } else {
        for (scale, name) in [(1_000_000_000_000u64, "trillion"), (1_000_000_000, "billion"), (1_000_000, "million"), (1_000, "thousand")] {
            if n >= scale {
                number(n / scale, out);
                out.push(name.to_string());
                if n % scale != 0 {
                    number(n % scale, out);
                }
                return;
            }
        }
    }
}

/// A year as people say it: 1984 "nineteen eighty four", 1905 "nineteen oh five", 2000 "two
/// thousand", 2026 "twenty twenty six".
pub fn year(n: u64, out: &mut alloc::vec::Vec<alloc::string::String>) {
    use alloc::string::ToString;
    if n % 1000 < 10 && n / 1000 == 2 || n % 100 == 0 && n % 1000 == 0 {
        number(n, out);
        return;
    }
    number(n / 100, out);
    if n % 100 == 0 {
        out.push("hundred".to_string());
    } else if n % 100 < 10 {
        out.push("oh".to_string());
        number(n % 100, out);
    } else {
        number(n % 100, out);
    }
}

/// "first", "second", "twenty third" (for 1st, 2nd, 23rd).
pub fn ordinal(n: u64, out: &mut alloc::vec::Vec<alloc::string::String>) {
    use alloc::string::String;
    number(n, out);
    let Some(last) = out.pop() else { return };
    let w = match last.as_str() {
        "one" => String::from("first"),
        "two" => String::from("second"),
        "three" => String::from("third"),
        "five" => String::from("fifth"),
        "eight" => String::from("eighth"),
        "nine" => String::from("ninth"),
        "twelve" => String::from("twelfth"),
        s if s.ends_with('y') => alloc::format!("{}ieth", &s[..s.len() - 1]),
        s => alloc::format!("{}th", s),
    };
    out.push(w);
}

/// A Roman numeral's value (for "Chapter IV"), if it is one.
pub fn roman(s: &str) -> Option<u64> {
    if s.is_empty() || s.len() > 8 {
        return None;
    }
    let v = |c: u8| match c {
        b'I' => Some(1),
        b'V' => Some(5),
        b'X' => Some(10),
        b'L' => Some(50),
        b'C' => Some(100),
        b'D' => Some(500),
        b'M' => Some(1000),
        _ => None,
    };
    let b = s.as_bytes();
    let mut total = 0i64;
    for i in 0..b.len() {
        let a = v(b[i])?;
        let next = if i + 1 < b.len() { v(b[i + 1])? } else { 0 };
        total += if a < next { -a } else { a };
    }
    (total > 0).then_some(total as u64)
}
