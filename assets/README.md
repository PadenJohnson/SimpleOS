# assets: built-in pictures and data

Built into the kernel when it's compiled (except the demo songs' cover, which goes on the USB
stick with them).

| Folder | What's in it |
|---|---|
| `wallpapers/` | The five desktop photos (autumn, field, forest, snow, sunset), CC0 from Wikimedia Commons; see [CREDITS.md](wallpapers/CREDITS.md). `thumbs/` holds their small previews for Settings |
| `speech/` | The natural voice's pronouncing dictionary (`lexicon.tsv.xz`: 124,099 words in IPA), made by `tools/speechtest/mklexicon.sh` from the CMU Pronouncing Dictionary's word list (BSD-style licence; its words only) as espeak-ng (GPL-3) says them |
| `hyph/` | TeX's American English hyphenation patterns (`hyph-en-us.tex`, Gerard Kuiken's set built on Knuth's, from the hyph-utf8 project; copying permitted with its notice kept, which the file carries), for Books' justified pages |
| `spell/` | The spelling dictionary (`en.dict`), made from SCOWL's word lists by `tools/spell/mkdict.py`; see [SCOWL-Copyright.txt](spell/SCOWL-Copyright.txt) |
| `demo-songs-cover.jpg` | The cover of the demo songs on a new Theos stick (`tools/make-demo-music.sh`), drawn for Theos (public domain) |
