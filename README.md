<h1 align="center">Theos</h1>

<p align="center">
  <b>A calm, complete computer for the family.</b><br>
  Photos, documents, videos, music, books and games, with no internet, no accounts and no passwords.<br>
  An operating system written from scratch in Rust for 64-bit PCs and the Raspberry Pi 4.
</p>

<p align="center">
  <a href="https://github.com/PadenJohnson/Theos/releases/tag/latest"><img alt="Download the latest USB image" src="https://img.shields.io/badge/download-latest%20USB%20image-2e86de?logo=github"></a>
  <a href="https://github.com/PadenJohnson/Theos/releases/tag/family-pack"><img alt="Download the Family Pack" src="https://img.shields.io/badge/download-Family%20Pack-6c5ce7?logo=github"></a>
  <a href="https://ko-fi.com/paden140"><img alt="Support Theos on Ko-fi" src="https://img.shields.io/badge/Ko--fi-support%20Theos-ff5e5b?logo=kofi&logoColor=white"></a>
  <a href="LICENSE"><img alt="License: GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-blue"></a>
</p>

<p align="center">
  <img src="docs/screenshots/desktop.jpg" width="900" alt="The Theos desktop: a big clock over an autumn photo, and the Applications menu open above the slim dock, both frosted glass with the trees' colours glowing through, the app icons lit">
</p>

Theos began as an operating system for a family computer: somewhere for Grandma to keep
her photos and enjoy them, with nothing to log in to, nothing to download and nothing to
break. It looks and works the way people already know computers, with real tools for photos,
documents and videos, plain enough for anyone, and careful with your files. It starts from a
USB stick and can be installed on the computer's own disk. (Until December 2026 it was called
SimpleOS; sticks, installed computers and backups made then go on working.)

## For the whole family

- **Your photos, looked after.** Every kind of photo, iPhone's too, in one place; an easy
  editor; old prints' dust, hairs and faded colours mended; duplicates found; a photo frame
  and screensaver; prints at 4x6, 5x7, Letter and A4.
- **Familiar and calm.** Windows, a dock and folders as people already know them, big clear
  text and plain words, and nothing that changes or asks for attention by itself.
- **Easy at any age.** A bigger pointer, larger text, a magnifier, one click to open things,
  Undo after deleting, and short guides with pictures that point at the real buttons.
- **Kids mode.** A grown-up PIN, only the apps you choose, family files that can't be deleted,
  breaks and a bedtime.
- **Everyone their own desktop.** A name, a picture and their own background, text size,
  notes, calendar and playlists for each person, with a PIN if they want one.
- **Books, read aloud.** Nineteen books on a new stick, most with their pictures (Peter
  Rabbit, Mother Goose, Winnie-the-Pooh, the Wizard of Oz), and a natural voice that reads
  books, articles and documents to you.
- **Videos, music and CDs.** Videos from phones and cameras, home-made DVDs, music with
  albums and covers, CDs copied in, and a simple video editor for photos and clips.
- **Birthdays, reminders and everyday tools.** A calendar with holidays and birthdays under
  the clock, reminders, alarms, a kitchen timer, contacts and notes.
- **Letters, sums and forms.** Word and Excel files, PDFs filled in and signed, spelling
  wherever you type, and printing to USB and home network printers.
- **Wikipedia and email, offline.** The encyclopedia (children's editions too) and the email
  your email program saved, read without the internet.
- **Private and careful.** No internet, no accounts, no ads and nothing collected. Deleting
  goes to a recycle bin, backups keep older versions, and other systems' files are never touched.
- **Runs on what you have.** 64-bit PCs old and new (UEFI or BIOS, Secure Boot on or off) and
  the Raspberry Pi 4; the whole desktop in 256 MB of memory, working 2.6 seconds after Theos
  starts on a 2012 laptop.
- **Something to play.** Pinball, Solitaire, FreeCell, Mines and Sudoku, and Experiments: ink
  in water, a pond, a beach, planets and more, worked out from real physics as you watch.

Everything, app by app, is in [docs/features.md](docs/features.md).

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/photos.jpg" alt="The photo editor: an autumn photo with a histogram, Auto, and Light sliders for exposure, contrast, highlights, shadows, whites and blacks"><br><b>Photos</b>: an easy editor, with Auto, presets, crop and before/after</td>
    <td width="50%"><img src="docs/screenshots/photos-fix.jpg" alt="An old print after the Fix tab: its colours back, the dust and hairs gone"><br><b>Old prints mended</b>: dust and hairs filled in, faded colours brought back</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/books.jpg" alt="The Books shelf with picture books and illustrated classics: Peter Rabbit, Mother Goose, the Wizard of Oz, Winnie-the-Pooh and more"><br><b>Books</b>: picture books and classics with their pictures, read aloud if you like</td>
    <td><img src="docs/screenshots/videos.jpg" alt="The Videos app playing Steamboat Willie (1928)"><br><b>Videos</b>: from phones, cameras and DVDs (here Steamboat Willie, 1928)</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/calendar.jpg" alt="The Calendar showing November 2026, with Veterans Day and Thanksgiving marked"><br><b>Calendar</b>: holidays, birthdays and events, also shown under the clock</td>
    <td><img src="docs/screenshots/games.jpg" alt="Neon Grill, an original pinball machine in 3D"><br><b>Games</b>: Neon Grill pinball and the classic card and puzzle games</td>
  </tr>
</table>

More: [every screenshot](docs/screenshots.md).

## Get started

1. Download **`theos.img.xz`** (about 1.1 GB, with the Family Pack) from the [latest release](https://github.com/PadenJohnson/Theos/releases/tag/latest).
   It's rebuilt and tested automatically every time the code changes.
2. Write it to a USB stick with [Rufus](https://rufus.ie) (DD image mode) or
   [balenaEtcher](https://etcher.balena.io). This erases the stick; 4 GB or more, and 8 GB or
   more leaves room for your own photos.
3. Start the PC from the stick (the boot menu key at power-on, often F8, F11 or F12). Secure Boot
   can stay on: the first time, approve Theos once in the blue screen.

On a **Raspberry Pi 4**, use **`theos-pi.img.xz`** instead: see [docs/raspberry-pi.md](docs/raspberry-pi.md).
Your photos and documents are kept on the stick itself; to keep Theos on the computer for
good, open **Disks** and choose **Install Theos here**. The full walk-through is in
[docs/real-pc-guide.md](docs/real-pc-guide.md).

**The Family Pack comes with it:** 25 cartoons and short films (Steamboat Willie, Felix the
Cat, Popeye...), 29 songs and pieces of music, 26 photos and 25 picture books, all in the
public domain. At the first start Theos puts them in Photos, Videos, Music and Books, yours to
keep or delete. (For a stick made by hand, it's also [a download of its own](https://github.com/PadenJohnson/Theos/releases/tag/family-pack).)

## Support Theos

Theos is free, with no ads and nothing collected, and it's made in spare time. If it's useful
to your family, you can support its development on Ko-fi:

<a href="https://ko-fi.com/paden140"><img height="36" src="https://storage.ko-fi.com/cdn/kofi2.png?v=6" alt="Support Theos on Ko-fi"></a>

## For developers

Theos is one Rust program on the bare machine: no Linux underneath and no C library, about
231,000 lines with its own drivers, decoders, 3D graphics and physics.
[docs/under-the-hood.md](docs/under-the-hood.md) has the measured figures, every highlight in
full, the hardware it runs on and how the code is laid out;
[docs/development.md](docs/development.md) covers building, testing and the release hook.

```sh
git clone https://github.com/PadenJohnson/Theos.git && cd Theos
./run.sh            # build and run it in a QEMU window
./test.sh --help    # headless tests that drive the mouse and keyboard and take screenshots
tools/make-usb.sh   # build dist/theos.img for a real PC (--pi for a Raspberry Pi 4)
```

Theos starts with its own boot loader ([`loader/`](loader), for UEFI, old BIOS and the
Raspberry Pi, with Secure Boot through [shim](https://github.com/rhboot/shim)). It's built on
[Noto](https://fonts.google.com/noto) fonts, public-domain photos, music, films and books, and a
few small Rust crates: [all the credits](docs/credits.md).

## License

Theos is free software under the [GNU General Public License v3.0](LICENSE).
