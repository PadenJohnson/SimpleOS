#!/usr/bin/env python3
"""Make src/keymaps.rs: Solon's keyboard layouts, from the layouts every Linux desktop uses.

The layouts come from xkeyboard-config (the files under /usr/share/X11/xkb/symbols, MIT-style
licences), resolved by xkbcomp; the names of their symbols are turned into characters with
X11's keysymdef.h. Needs: xkb-data, x11-xkb-utils (xkbcomp), x11proto-dev (keysymdef.h).

    python3 tools/make-keymaps.py > src/keymaps.rs

For each layout, the 48 keys that carry characters (the PC keyboard's four rows, the key left of
1 and the extra key beside the left Shift on European keyboards), four levels each: plain,
Shift, AltGr, Shift+AltGr. A dead key (an accent that waits for its letter) is written as the
accent's combining character; the table at the end says what each makes with each letter.
"""
import re, subprocess, sys, tempfile, os, unicodedata

# (name shown in Settings, xkb layout, variant)
LAYOUTS = [
    ("English (US)", "us", ""),
    ("English (US intl.)", "us", "intl"),
    ("English (UK)", "gb", ""),
    ("English (Ireland)", "ie", ""),
    ("Dvorak", "us", "dvorak"),
    ("Colemak", "us", "colemak"),
    ("German", "de", ""),
    ("German (Austria)", "at", ""),
    ("German (Swiss)", "ch", ""),
    ("French", "fr", ""),
    ("French (Belgium)", "be", ""),
    ("French (Canada)", "ca", ""),
    ("French (Swiss)", "ch", "fr"),
    ("Spanish", "es", ""),
    ("Spanish (Latin Am.)", "latam", ""),
    ("Italian", "it", ""),
    ("Portuguese", "pt", ""),
    ("Portuguese (Brazil)", "br", ""),
    ("Dutch", "nl", ""),
    ("Danish", "dk", ""),
    ("Norwegian", "no", ""),
    ("Swedish", "se", ""),
    ("Finnish", "fi", ""),
    ("Icelandic", "is", ""),
    ("Polish", "pl", ""),
    ("Czech", "cz", ""),
    ("Slovak", "sk", ""),
    ("Hungarian", "hu", ""),
    ("Romanian", "ro", ""),
    ("Croatian", "hr", ""),
    ("Slovenian", "si", ""),
    ("Estonian", "ee", ""),
    ("Latvian", "lv", ""),
    ("Lithuanian", "lt", ""),
    ("Turkish", "tr", ""),
    ("Greek", "gr", ""),
    ("Russian", "ru", ""),
    ("Ukrainian", "ua", ""),
    ("Bulgarian", "bg", ""),
    ("Serbian", "rs", ""),
]

# Set 1 scancodes of the 48 keys, with xkb's names for them.
KEYS = ([(0x29, "TLDE")] + [(0x02 + i, "AE%02d" % (i + 1)) for i in range(12)] + [(0x10 + i, "AD%02d" % (i + 1)) for i in range(12)]
        + [(0x1E + i, "AC%02d" % (i + 1)) for i in range(11)] + [(0x2B, "BKSL")] + [(0x2C + i, "AB%02d" % (i + 1)) for i in range(10)] + [(0x56, "LSGT")])

# Dead keys as their combining characters (only accents that make letters Unicode has whole).
DEAD = {"grave": 0x300, "acute": 0x301, "circumflex": 0x302, "tilde": 0x303, "macron": 0x304, "breve": 0x306, "abovedot": 0x307, "diaeresis": 0x308,
        "abovering": 0x30A, "doubleacute": 0x30B, "caron": 0x30C, "cedilla": 0x327, "ogonek": 0x328, "belowdot": 0x323, "hook": 0x309, "horn": 0x31B,
        "belowcomma": 0x326, "doublegrave": 0x30F, "invertedbreve": 0x311}
# What a dead key gives with a space after it.
SPACING = {0x300: "`", 0x301: "´", 0x302: "^", 0x303: "~", 0x304: "¯", 0x306: "˘", 0x307: "˙", 0x308: "¨", 0x30A: "°", 0x30B: "˝", 0x30C: "ˇ", 0x327: "¸", 0x328: "˛"}


def keysyms():
    table = {}
    for line in open("/usr/include/X11/keysymdef.h", encoding="utf-8", errors="replace"):
        m = re.match(r"#define XK_(\w+)\s+0x([0-9a-fA-F]+)(?:\s*/\*\s*\(?U\+([0-9A-Fa-f]{4,6}))?", line)
        if not m:
            continue
        name, value, uni = m.group(1), int(m.group(2), 16), m.group(3)
        if name in table:
            continue
        if uni:
            table[name] = int(uni, 16)
        elif 0x20 <= value < 0x7F or 0xA0 <= value < 0x100:
            table[name] = value
        elif value >= 0x01000000:
            table[name] = value - 0x01000000
    return table


SYMS = keysyms()


def char_of(sym):
    sym = sym.strip()
    if sym.startswith("dead_"):
        return DEAD.get(sym[5:], 0)
    if re.fullmatch(r"U[0-9A-Fa-f]{4,6}", sym):
        return int(sym[1:], 16)
    if re.fullmatch(r"0x100[0-9A-Fa-f]{4}", sym):
        return int(sym, 16) - 0x01000000
    c = SYMS.get(sym, 0)
    # (Private-use and control characters: nothing to type.)
    return c if c >= 0x20 and not (0xE000 <= c <= 0xF8FF) and c != 0x7F else 0


def layout(xkb, variant):
    src = 'xkb_keymap { xkb_keycodes { include "evdev+aliases(qwerty)" }; xkb_types { include "complete" }; xkb_compat { include "complete" }; xkb_symbols { include "pc+%s" }; };' % (
        xkb + ("(%s)" % variant if variant else ""))
    with tempfile.TemporaryDirectory() as d:
        open(os.path.join(d, "in.xkb"), "w").write(src)
        r = subprocess.run(["xkbcomp", "-xkb", "in.xkb", "out.xkb"], cwd=d, capture_output=True, text=True)
        if not os.path.exists(os.path.join(d, "out.xkb")):
            sys.exit("xkbcomp failed for %s %s: %s" % (xkb, variant, r.stderr[-400:]))
        text = open(os.path.join(d, "out.xkb")).read()
    found = {}
    for m in re.finditer(r"key\s+<(\w+)>\s*\{(.*?)\};", text, re.S):
        body = m.group(2)
        g = re.search(r"symbols\[Group1\]\s*=\s*\[(.*?)\]", body, re.S) or re.search(r"\[(.*?)\]", body, re.S)
        if g:
            found[m.group(1)] = [char_of(s) for s in g.group(1).split(",")]
    rows = []
    for _, name in KEYS:
        levels = (found.get(name, []) + [0, 0, 0, 0])[:4]
        # (A level that only repeats what's below it says nothing new.)
        if levels[2] == levels[0] and levels[3] == levels[1]:
            levels[2] = levels[3] = 0
        rows.append(levels)
    return rows


def rust_char(c):
    if c == 0:
        return "'\\0'"
    if c in (0x27, 0x5C):
        return "'\\%s'" % chr(c)
    return "'%s'" % chr(c) if 0x20 < c < 0x7F else "'\\u{%x}'" % c


def main():
    tables = [(name, layout(x, v)) for name, x, v in LAYOUTS]
    marks = sorted({c for _, rows in tables for lv in rows for c in lv if 0x300 <= c < 0x370})
    bases = sorted({c for _, rows in tables for lv in rows for c in lv[:2] if c and unicodedata.category(chr(c)).startswith("L")} | set(range(0x41, 0x5B)) | set(range(0x61, 0x7B)))
    compose = []
    for mk in marks:
        if mk in SPACING:
            compose.append((mk, 0x20, ord(SPACING[mk])))
        for b in bases:
            n = unicodedata.normalize("NFC", chr(b) + chr(mk))
            if len(n) == 1:
                compose.append((mk, b, ord(n)))
    compose.sort()
    out = []
    out.append("//! Keyboard layouts: what each key types, plain and with Shift, AltGr and both.")
    out.append("//!")
    out.append("//! Made by tools/make-keymaps.py from xkeyboard-config's layouts (the ones every Linux desktop")
    out.append("//! uses; MIT-style licences): don't edit by hand. A dead key (an accent that waits for its")
    out.append("//! letter) is the accent's combining character; `COMPOSE` says what it makes with a letter.")
    out.append("")
    out.append("/// The set 1 scancodes of the keys a layout gives characters to, in the tables' order.")
    out.append("pub const SCANCODES: [u8; %d] = [%s];" % (len(KEYS), ", ".join("0x%02X" % sc for sc, _ in KEYS)))
    out.append("")
    out.append("pub struct Layout {")
    out.append("    pub name: &'static str,")
    out.append("    /// For each of `SCANCODES`: plain, Shift, AltGr, Shift+AltGr ('\\0': nothing).")
    out.append("    pub keys: [[char; 4]; %d]," % len(KEYS))
    out.append("}")
    out.append("")
    out.append("pub static LAYOUTS: [Layout; %d] = [" % len(tables))
    for name, rows in tables:
        out.append("    Layout {")
        out.append('        name: "%s",' % name)
        out.append("        keys: [")
        for i in range(0, len(rows), 4):
            out.append("            " + " ".join("[%s]," % ", ".join(rust_char(c) for c in lv) for lv in rows[i:i + 4]))
        out.append("        ],")
        out.append("    },")
    out.append("];")
    out.append("")
    out.append("/// (accent, letter, what they make together), in order; with a space, the accent by itself.")
    out.append("pub static COMPOSE: [(char, char, char); %d] = [" % len(compose))
    for i in range(0, len(compose), 6):
        out.append("    " + " ".join("(%s, %s, %s)," % tuple(rust_char(c) for c in t) for t in compose[i:i + 6]))
    out.append("];")
    print("\n".join(out))


if __name__ == "__main__":
    main()
