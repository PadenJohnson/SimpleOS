#!/usr/bin/env bash
# Download the demo books the USB image carries for the Books app: ten classics from Standard
# Ebooks (standardebooks.org), carefully made public-domain editions that Standard Ebooks
# releases under CC0 (no rights reserved). Kept in ~/.cache/solon-books (or $1) and checked:
# each must be an EPUB (a zip starting with "mimetype"). tools/make-usb.sh puts them in the
# image's books/ folder.
#   tools/get-demo-books.sh [folder]
set -euo pipefail
out=${1:-$HOME/.cache/solon-books}
mkdir -p "$out"
books=(
  jane-austen/pride-and-prejudice
  frances-hodgson-burnett/the-secret-garden
  arthur-conan-doyle/the-adventures-of-sherlock-holmes
  louisa-may-alcott/little-women
  charles-dickens/a-christmas-carol
  l-m-montgomery/anne-of-green-gables
  l-frank-baum/the-wonderful-wizard-of-oz
  robert-louis-stevenson/treasure-island
  kenneth-grahame/the-wind-in-the-willows
  mark-twain/the-adventures-of-tom-sawyer
)
for b in "${books[@]}"; do
  name=$(basename "$b")
  [ -s "$out/$name.epub" ] && continue
  page=$(curl -sfL "https://standardebooks.org/ebooks/$b") || { echo "can't open $b" >&2; exit 1; }
  # The plain EPUB (not the Kobo or "advanced" one).
  link=$(printf '%s' "$page" | grep -o 'href="[^"]*/downloads/[^"]*\.epub"' | grep -v 'kepub\|_advanced' | head -1 | sed 's/^href="//; s/"$//')
  [ -n "$link" ] || { echo "no EPUB link for $b" >&2; exit 1; }
  # The link first gives a "download started" page; ?source=download is the file itself.
  curl -sfL "https://standardebooks.org$link?source=download" -o "$out/$name.part"
  head -c 64 "$out/$name.part" | grep -aq "mimetypeapplication/epub+zip" || { echo "$b isn't an EPUB" >&2; rm -f "$out/$name.part"; exit 1; }
  mv "$out/$name.part" "$out/$name.epub"
  echo "$name.epub $(stat -c %s "$out/$name.epub") bytes"
done
cat > "$out/CREDITS.txt" <<'TXT'
These books are Standard Ebooks editions (https://standardebooks.org), produced by
volunteers from public-domain texts and released under CC0 1.0: no rights reserved. Their
original texts are in the public domain in the United States.
TXT
du -sh "$out"
