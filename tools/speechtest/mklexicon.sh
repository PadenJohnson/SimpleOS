#!/usr/bin/env bash
# Make the natural voice's pronouncing dictionary (assets/speech/lexicon.tsv.xz): every word of
# the CMU Pronouncing Dictionary's list (its words only: BSD-style licence), each as espeak-ng
# (GPL-3, as Theos) says it on its own in American English IPA, the way Piper's voices were
# trained. Needs curl, xz and espeak-ng (an unpacked one: ESPEAK=/path/to/root, with
# usr/bin/espeak-ng and usr/lib/<arch>/espeak-ng-data in it).
#   tools/speechtest/mklexicon.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -sfL -o "$tmp/cmudict.dict" https://raw.githubusercontent.com/cmusphinx/cmudict/master/cmudict.dict
# Plain words only (letters and apostrophes inside), each once.
sed -E 's/ .*//; s/\([0-9]+\)$//' "$tmp/cmudict.dict" | tr 'A-Z' 'a-z' | grep -E "^[a-z][a-z']*[a-z]$|^[a-z]$" | LC_ALL=C sort -u > "$tmp/words.txt"
if [ -n "${ESPEAK:-}" ]; then
  lib=$(dirname "$(find "$ESPEAK" -path '*/lib/*' -name espeak-ng-data -type d | head -1)")
  run() { LD_LIBRARY_PATH="$lib" "$ESPEAK/usr/bin/espeak-ng" --path="$lib/espeak-ng-data" "$@"; }
else
  run() { espeak-ng "$@"; }
fi
# One word a line, each a sentence of its own: one line out for each.
sed 's/$/./' "$tmp/words.txt" | run -v en-us -q --ipa -f /dev/stdin > "$tmp/ipa.txt"
[ "$(wc -l < "$tmp/words.txt")" = "$(wc -l < "$tmp/ipa.txt")" ] || { echo "mklexicon.sh: espeak-ng's lines don't match the words" >&2; exit 1; }
# Short words espeak-ng reads as abbreviations ("vi": Roman six) are left to Theos's rules.
paste -d'\t' "$tmp/words.txt" "$tmp/ipa.txt" | awk -F'\t' '$2 != "" { gsub(/ +/, " ", $2); sub(/^ /, "", $2); if (!(index($2, " ") && length($1) <= 4)) print $1 "\t" $2 }' > "$tmp/lexicon.tsv"
xz -9e -c "$tmp/lexicon.tsv" > assets/speech/lexicon.tsv.xz
echo "assets/speech/lexicon.tsv.xz: $(wc -l < "$tmp/lexicon.tsv") words, $(stat -c %s assets/speech/lexicon.tsv.xz) bytes"
