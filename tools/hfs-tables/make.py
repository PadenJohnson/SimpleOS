#!/usr/bin/env python3
"""Make src/fs/hfs_tables.rs: the two tables Solon needs to write HFS+ names the way a Mac
does.

  python3 tools/hfs-tables/make.py <case-fold-table.c> > src/fs/hfs_tables.rs

1. Apple's case-folding table (Technote 1150, "HFS Plus Volume Format", the gLowerCaseTable
   that FastUnicodeCompare uses to order names in a case-insensitive catalog). It's read
   from any C file that has it as a u16 array in Apple's layout (a 256-entry high-byte
   table, then 256-entry subtables). Only the entries that differ from the character itself
   are kept, as sorted pairs.
2. Canonical decomposition as HFS+ stores names (and, for showing them, the pairs Unicode
   3.2's NFC puts back together): Unicode 3.2's (Python keeps that version
   as unicodedata.ucd_3_2_0, the one macOS uses), leaving out what Technote 1150 says not to
   decompose: U+2000-U+2FFF, U+F900-U+FAFF (and everything outside the BMP). Hangul
   syllables are decomposed by formula in the Rust code, so they're left out here too.
"""
import re
import sys
import unicodedata

src = open(sys.argv[1]).read()
body = src[src.index("case_fold_table[] = {"):]
body = body[:body.index("};")]
body = re.sub(r"/\*.*?\*/", "", body, flags=re.S)
body = re.sub(r"//[^\n]*", "", body)
nums = [int(x, 16) for x in re.findall(r"0x[0-9A-Fa-f]{4}", body)]
assert len(nums) % 256 == 0, len(nums)


def fold(c):
    t = nums[c >> 8]
    return nums[t + (c & 0xFF)] if t else c


pairs = [(c, fold(c)) for c in range(0x10000) if fold(c) != c]
ucd = unicodedata.ucd_3_2_0
dec = []
for c in range(0xC0, 0x10000):
    if 0x2000 <= c <= 0x2FFF or 0xF900 <= c <= 0xFAFF or 0xAC00 <= c <= 0xD7A3 or 0xD800 <= c <= 0xDFFF:
        continue
    d = ucd.normalize("NFD", chr(c))
    if d != chr(c):
        units = [ord(x) for x in d]
        assert all(u < 0x10000 for u in units) and len(units) <= 4, (hex(c), units)
        dec.append((c, units))
# Pairs a decomposed name is put back together from (for showing names): each canonical
# two-character decomposition that Unicode 3.2's NFC really composes.
comp = []
for c in range(0xC0, 0x10000):
    if 0xAC00 <= c <= 0xD7A3 or 0xD800 <= c <= 0xDFFF:
        continue
    d = ucd.decomposition(chr(c))
    if not d or d.startswith("<"):
        continue
    parts = [int(x, 16) for x in d.split()]
    if len(parts) == 2 and all(p < 0x10000 for p in parts) and ucd.normalize("NFC", chr(parts[0]) + chr(parts[1])) == chr(c):
        comp.append((parts[0], parts[1], c))
comp.sort()
flat = []
index = []
for c, units in dec:
    index.append((c, len(flat), len(units)))
    flat.extend(units)

out = []
out.append("//! Tables for writing HFS+ names (made by tools/hfs-tables/make.py; don't edit).")
out.append("//!")
out.append("//! FOLD: Apple's case-folding table from Technote 1150, the characters it changes: (character,")
out.append("//! what it compares as; 0 = ignored). DECOMP: Unicode 3.2 canonical decompositions as HFS+")
out.append("//! stores them: (character, where in DECOMP_UNITS, how many). COMPOSE: the pairs Unicode 3.2")
out.append("//! puts back together: (first, second, the two as one), for showing names.")
out.append("")
out.append("pub static FOLD: [(u16, u16); %d] = [" % len(pairs))
for i in range(0, len(pairs), 8):
    out.append("    " + " ".join("(0x%04X, 0x%04X)," % p for p in pairs[i:i + 8]))
out.append("];")
out.append("")
out.append("pub static DECOMP: [(u16, u16, u8); %d] = [" % len(index))
for i in range(0, len(index), 6):
    out.append("    " + " ".join("(0x%04X, %d, %d)," % p for p in index[i:i + 6]))
out.append("];")
out.append("")
out.append("pub static DECOMP_UNITS: [u16; %d] = [" % len(flat))
for i in range(0, len(flat), 12):
    out.append("    " + " ".join("0x%04X," % u for u in flat[i:i + 12]))
out.append("];")
out.append("")
out.append("pub static COMPOSE: [(u16, u16, u16); %d] = [" % len(comp))
for i in range(0, len(comp), 6):
    out.append("    " + " ".join("(0x%04X, 0x%04X, 0x%04X)," % p for p in comp[i:i + 6]))
out.append("];")
print("\n".join(out))
sys.stderr.write("%d folds, %d decompositions (%d units)\n" % (len(pairs), len(index), len(flat)))
