# Credits

Theos is built on:

- [shim](https://github.com/rhboot/shim) for Secure Boot. Theos's own boot loader speaks
  [Limine](https://github.com/limine-bootloader/limine)'s boot protocol (Theos started with
  Limine until December 2026), and its Ed25519 follows [TweetNaCl](https://tweetnacl.cr.yp.to/)
  (public domain).
- [Noto](https://fonts.google.com/noto) fonts by Google (SIL Open Font License) and
  [SCOWL](http://wordlist.aspell.net/) word lists for spelling.
- Desktop photos released as CC0 by photographers on Wikimedia Commons
  ([credits](../assets/wallpapers/CREDITS.md)).
- Demo songs in the public domain from Wikimedia Commons: the United States Marine Band and
  Air Force Band, Musopen, James Brigham (CC0), and Victor recordings by Sergei Rachmaninoff
  (1923) and Paul Whiteman's orchestra with George Gershwin (1924); the list is in
  `tools/make-demo-music.sh` and in CREDITS.txt next to the songs.
- Nineteen e-books in the public domain: sixteen with their pictures from
  [Project Gutenberg](https://www.gutenberg.org) (each with the Project Gutenberg License,
  under which it may be shared freely) and three from
  [Standard Ebooks](https://standardebooks.org) (CC0); the list is in
  `tools/get-demo-books.sh` and in CREDITS.txt next to the books.
- The Family Pack: films, music and photos from [Wikimedia Commons](https://commons.wikimedia.org)
  (public domain or CC0; each file's own page is in CREDITS.txt beside it), carols sung by
  [LibriVox](https://librivox.org)'s volunteers, and children's books from Project Gutenberg;
  the lists are in `tools/make-family-pack.py`.
- The natural voice: [Piper](https://github.com/rhasspy/piper)'s VITS voices (MIT), its
  "Kathleen" voice trained on a CC0 data set; pronunciations from the
  [CMU Pronouncing Dictionary](https://github.com/cmusphinx/cmudict)'s word list as
  [espeak-ng](https://github.com/espeak-ng/espeak-ng) (GPL-3) says them.
- Small Rust crates: limine, x86_64, spin, linked_list_allocator (for big blocks), zune-jpeg and zune-png,
  jpeg-encoder, miniz_oxide, ruzstd, ttf-parser, noto-sans-mono-bitmap and libm, and Isaac Woods'
  [acpi](https://github.com/rust-osdev/acpi) crate for running laptops' battery code.
- Keyboard layouts from [xkeyboard-config](https://www.freedesktop.org/wiki/Software/XKeyboardConfig/)
  (MIT-style licences), the layouts every Linux desktop uses.
- Laptop ACPI tables shared through the [Linux hardware database](https://github.com/linuxhw/ACPI),
  which the battery code is checked against.
- Reference: the [nouveau](https://nouveau.freedesktop.org/) project's work on NVIDIA hardware,
  Linux's drivers for how hardware behaves, and FFmpeg, which every decoder is checked against.

The video in the screenshots is Steamboat Willie (1928), public domain in the United States
since 2024.
