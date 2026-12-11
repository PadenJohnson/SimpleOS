#!/usr/bin/env bash
# Download the demo books the USB image carries for the Books app: ten classics from Standard
# Ebooks (standardebooks.org), carefully made public-domain editions that Standard Ebooks
# releases under CC0 (no rights reserved). Kept in ~/.cache/theos-books (or the folder given)
# and checked: each must be an EPUB (a zip starting with "mimetype"). tools/make-usb.sh puts
# them in the image's books/ folder.
# With --kids: fifteen children's classics instead (Alice, Peter Pan, Winnie-the-Pooh, The
# Jungle Book, Beatrix Potter's tales...), kept in ~/.cache/theos-books-kids, for a
# "Children's books" folder in Theos storage (Books finds books in folders inside Books).
#   tools/get-demo-books.sh [--kids] [folder]
set -euo pipefail
kids=0
if [ "${1:-}" = "--kids" ]; then kids=1; shift; fi
suffix=""
if [ $kids = 1 ]; then suffix=-kids; fi
out=${1:-$HOME/.cache/theos-books$suffix}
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
if [ $kids = 1 ]; then
  books=(
    lewis-carroll/alices-adventures-in-wonderland/john-tenniel
    lewis-carroll/through-the-looking-glass/john-tenniel
    j-m-barrie/peter-and-wendy
    a-a-milne/winnie-the-pooh
    beatrix-potter/short-fiction
    rudyard-kipling/the-jungle-book
    rudyard-kipling/just-so-stories
    anna-sewell/black-beauty
    e-nesbit/the-railway-children
    e-nesbit/five-children-and-it
    frances-hodgson-burnett/a-little-princess
    hugh-lofting/the-story-of-doctor-dolittle
    carlo-collodi/the-adventures-of-pinocchio
    johanna-spyri/heidi/elisabeth-p-stork
    l-frank-baum/ozma-of-oz
  )
fi
for b in "${books[@]}"; do
  # The book's name (not the translator's or illustrator's at the end).
  name=$(printf '%s' "$b" | cut -d/ -f2)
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
