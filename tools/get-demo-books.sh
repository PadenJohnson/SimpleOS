#!/usr/bin/env bash
# Download the demo books the USB image carries for the Books app, kept in
# ~/.cache/theos-books-illustrated (or the folder given); tools/make-usb.sh puts them in the
# image's books/ folder. Most have their pictures, so they're fun for children too:
#   - nine picture books for small children (Peter Rabbit, Tom Kitten and Jemima Puddle-Duck
#     with Beatrix Potter's own pictures, The Velveteen Rabbit, The Three Little Pigs, Johnny
#     Crow's Garden, The Real Mother Goose, Winnie-the-Pooh with E. H. Shepard's drawings,
#     The Night Before Christmas);
#   - seven classics in editions with their pictures (The Wonderful Wizard of Oz with W. W.
#     Denslow's, The Wind in the Willows, Treasure Island, A Christmas Carol with John Leech's,
#     The Adventures of Sherlock Holmes, The Secret Garden, Anne of Green Gables);
#   - three long novels as Standard Ebooks' careful editions, without pictures (the
#     illustrated ones are 15 to 25 MB each).
# The illustrated ones are Project Gutenberg's e-books (public domain in the US; each carries
# the Project Gutenberg License, under which it may be copied and given away), fetched from
# its mirror at gutenberg.pglaf.org a few seconds apart, as Project Gutenberg asks of tools,
# and left exactly as published. Standard Ebooks' are CC0. Each must be an EPUB (a zip
# starting with "mimetype").
# With --kids: fifteen children's classics from Standard Ebooks instead (Alice, Peter Pan,
# Winnie-the-Pooh, The Jungle Book, Beatrix Potter's tales...), kept in
# ~/.cache/theos-books-kids, for a "Children's books" folder in Theos storage (Books finds
# books in folders inside Books).
#   tools/get-demo-books.sh [--kids] [folder]
set -euo pipefail
kids=0
if [ "${1:-}" = "--kids" ]; then kids=1; shift; fi
if [ $kids = 1 ]; then
  out=${1:-$HOME/.cache/theos-books-kids}
else
  out=${1:-$HOME/.cache/theos-books-illustrated}
fi
mkdir -p "$out"

# Standard Ebooks: author/book[/illustrator].
se_books=(
  jane-austen/pride-and-prejudice
  louisa-may-alcott/little-women
  mark-twain/the-adventures-of-tom-sawyer
)
# Project Gutenberg: its number | the file's name here.
pg_books=(
  "14838|the-tale-of-peter-rabbit"
  "14837|the-tale-of-tom-kitten"
  "14814|the-tale-of-jemima-puddle-duck"
  "11757|the-velveteen-rabbit"
  "18155|the-story-of-the-three-little-pigs"
  "10469|johnny-crows-garden"
  "10607|the-real-mother-goose"
  "67098|winnie-the-pooh"
  "17135|the-night-before-christmas"
  "43936|the-wonderful-wizard-of-oz"
  "27805|the-wind-in-the-willows"
  "27780|treasure-island"
  "46|a-christmas-carol"
  "48320|the-adventures-of-sherlock-holmes"
  "17396|the-secret-garden"
  "64365|anne-of-green-gables"
)
if [ $kids = 1 ]; then
  se_books=(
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
  pg_books=()
fi

is_epub() { head -c 64 "$1" | grep -aq "mimetypeapplication/epub+zip"; }

for b in "${se_books[@]}"; do
  # The book's name (not the translator's or illustrator's at the end).
  name=$(printf '%s' "$b" | cut -d/ -f2)
  [ -s "$out/$name.epub" ] && continue
  page=$(curl -sfL "https://standardebooks.org/ebooks/$b") || { echo "can't open $b" >&2; exit 1; }
  # The plain EPUB (not the Kobo or "advanced" one).
  link=$(printf '%s' "$page" | grep -o 'href="[^"]*/downloads/[^"]*\.epub"' | grep -v 'kepub\|_advanced' | head -1 | sed 's/^href="//; s/"$//')
  [ -n "$link" ] || { echo "no EPUB link for $b" >&2; exit 1; }
  # The link first gives a "download started" page; ?source=download is the file itself.
  curl -sfL "https://standardebooks.org$link?source=download" -o "$out/$name.part"
  is_epub "$out/$name.part" || { echo "$b isn't an EPUB" >&2; rm -f "$out/$name.part"; exit 1; }
  mv "$out/$name.part" "$out/$name.epub"
  echo "$name.epub $(stat -c %s "$out/$name.epub") bytes"
done

for b in "${pg_books[@]}"; do
  id=${b%%|*} name=${b#*|}
  [ -s "$out/$name.epub" ] && continue
  # (The EPUB 3 with its pictures, as Project Gutenberg makes it.)
  curl -sfL -A "theos-get-demo-books" "https://gutenberg.pglaf.org/cache/epub/$id/pg$id-images-3.epub" -o "$out/$name.part" ||
    { echo "can't fetch Project Gutenberg's book $id" >&2; rm -f "$out/$name.part"; exit 1; }
  is_epub "$out/$name.part" || { echo "Project Gutenberg's book $id isn't an EPUB" >&2; rm -f "$out/$name.part"; exit 1; }
  mv "$out/$name.part" "$out/$name.epub"
  echo "$name.epub $(stat -c %s "$out/$name.epub") bytes"
  sleep 2
done

if [ $kids = 1 ]; then
  cat > "$out/CREDITS.txt" <<'TXT'
These books are Standard Ebooks editions (https://standardebooks.org), produced by
volunteers from public-domain texts and released under CC0 1.0: no rights reserved. Their
original texts are in the public domain in the United States.
TXT
else
  cat > "$out/CREDITS.txt" <<'TXT'
The demo books, and where they come from
========================================
Every one is in the public domain in the United States: the stories and their pictures.

With pictures, from Project Gutenberg (https://www.gutenberg.org), made by its volunteers.
Each e-book includes the Project Gutenberg License: it may be copied and given away freely.
  The Tale of Peter Rabbit, The Tale of Tom Kitten, The Tale of Jemima Puddle-Duck
      - Beatrix Potter, with her own pictures (ebooks 14838, 14837, 14814)
  The Velveteen Rabbit - Margery Williams, pictures by William Nicholson (11757)
  The Story of the Three Little Pigs, Johnny Crow's Garden - L. Leslie Brooke, with his
      own pictures (18155, 10469)
  The Real Mother Goose - pictures by Blanche Fisher Wright (10607)
  Winnie-the-Pooh - A. A. Milne, drawings by E. H. Shepard (67098)
  'Twas the Night before Christmas - Clement Clarke Moore, pictures by Jessie Willcox
      Smith (17135)
  The Wonderful Wizard of Oz - L. Frank Baum, pictures by W. W. Denslow (43936)
  The Wind in the Willows - Kenneth Grahame, pictures by Paul Bransom (27805)
  Treasure Island - Robert Louis Stevenson, pictures by Milo Winter (27780)
  A Christmas Carol - Charles Dickens, pictures by John Leech (46)
  The Adventures of Sherlock Holmes - Arthur Conan Doyle, the illustrated edition (48320)
  The Secret Garden - Frances Hodgson Burnett, with its colour plates (17396)
  Anne of Green Gables - L. M. Montgomery, pictures by M. A. and W. A. J. Claus (64365)

Without pictures, from Standard Ebooks (https://standardebooks.org), produced by volunteers
and released under CC0 1.0 (no rights reserved):
  Pride and Prejudice - Jane Austen
  Little Women - Louisa May Alcott
  The Adventures of Tom Sawyer - Mark Twain
TXT
fi
du -sh "$out"
