<h1 align="center">SimpleOS</h1>

<p align="center">
  <b>A calm, complete computer for the family.</b><br>
  Photos, documents, videos, music and games, with no internet, no accounts and no passwords.<br>
  An operating system written from scratch in Rust for 64-bit PCs and the Raspberry Pi 4.
</p>

<p align="center">
  <a href="https://github.com/PadenJohnson/SimpleOS/releases/tag/latest"><img alt="Download the latest USB image" src="https://img.shields.io/badge/download-latest%20USB%20image-2e86de?logo=github"></a>
  <a href="LICENSE"><img alt="License: GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-blue"></a>
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-b7410e?logo=rust">
  <img alt="Runs on 64-bit PCs with UEFI or BIOS, and the Raspberry Pi 4" src="https://img.shields.io/badge/runs%20on-64--bit%20PCs%20%26%20Raspberry%20Pi%204-555">
  <img alt="No network, on purpose" src="https://img.shields.io/badge/network-none%2C%20on%20purpose-2a9d8f">
</p>

<p align="center">
  <img src="docs/screenshots/desktop.jpg" width="900" alt="The SimpleOS desktop: a big clock over an autumn photo, and the Applications menu open above the slim dock">
</p>

SimpleOS began as an operating system for a family computer: somewhere for Grandma to keep
her photos and enjoy them, with nothing to log in to, nothing to download and nothing to
break. Everything stays on the computer, with real tools for photos, documents and videos,
plain enough for anyone, and careful with your files: nothing is changed or deleted without
asking, and a backup is one button. It starts from a USB stick and can be installed on the
PC's own disk. Inside the code it's called **Solon**.

## The idea

The idea of this OS is to be the most advanced while acceptable for people remembering the
past. Underneath, it uses today's hardware to the full: every processor core, its own
graphics drivers lighting a second monitor, every common photo and video format. On top, it
looks and works the way people already know computers: windows, a dock, folders, a big clock,
plain words instead of jargon, big clear text, and nothing that changes or asks for attention
by itself. New things arrive working, set up sensibly from the start (a second monitor simply
extends the desktop), with the choices in Settings for anyone who wants them.

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/photos.jpg" alt="The photo editor: an autumn photo with a histogram, Auto, and Light sliders for exposure, contrast, highlights, shadows, whites and blacks"><br><b>Photos</b>: a Lightroom-style editor, with presets, crop and before/after</td>
    <td width="50%"><img src="docs/screenshots/videos.jpg" alt="The Videos app playing Steamboat Willie (1928), at the Podunk Landing scene"><br><b>Videos</b>: Steamboat Willie (1928), played by Solon's own VP9 decoder</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/writer.jpg" alt="Writer with a short letter to the family"><br><b>Writer</b>: letters and Word documents, with spelling</td>
    <td><img src="docs/screenshots/calendar.jpg" alt="The Calendar showing November 2026, with Veterans Day and Thanksgiving marked"><br><b>Calendar</b>: holidays, birthdays and events, also shown under the desktop clock</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/settings.jpg" alt="Settings, choosing a desktop background from five nature photos and five colours"><br><b>Settings</b>: plain choices, like the desktop picture</td>
    <td><img src="docs/screenshots/games.jpg" alt="Neon Grill, an original pinball table with burger, donut and pie bumpers, a milkshake ramp and a dot-matrix score display"><br><b>Games</b>: Neon Grill, an original pinball table, plus Solitaire, FreeCell, Mines, Sudoku and a shooter</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/music.jpg" alt="Music playing Rhapsody in Blue from the Solon Demo Songs, with the album's cover in the player bar"><br><b>Music</b>: songs, albums and covers, with seven public-domain classics to start</td>
    <td><img src="docs/screenshots/soundedit.jpg" alt="The Sound Editor showing the waveform of Rachmaninoff's 1923 Minute Waltz with a part chosen"><br><b>Sound Editor</b>: trim, fade and even out a song, saved as a copy</td>
  </tr>
</table>

## Highlights

- **Photos at the heart of it.** Every common photo type (JPEG, PNG, iPhone HEIC, WebP, camera
  RAW and more), a Lightroom-style editor, a photo frame and screensaver, and printing in 4x6,
  5x7, Letter and A4.
- **Everyday documents.** Writer opens and saves Word files, Spreadsheets opens and saves Excel
  files, PDFs can be filled in, signed and combined, and spelling works everywhere you type.
- **The everyday things.** A Calendar with reminders, a Clock with alarms, a kitchen timer and a
  stopwatch, Contacts with everyone's birthdays, and Notes that save themselves.
- **Videos from phones, cameras and DVDs.** H.264, HEVC, VP9, MPEG-2 and more, with sound, all
  decoded by Solon itself and checked against FFmpeg; home-made DVDs play straight from the
  drive; and a simple video editor that makes MP4s.
- **Music, with seven classics to start.** A music player for MP3, M4A (AAC and Apple
  Lossless), FLAC, Ogg, Opus, WAV and AIFF with albums, covers, shuffle and repeat, and a Sound Editor to trim, fade and
  even out songs. A new stick comes with public-domain recordings, from Joplin's The
  Entertainer to Gershwin himself playing Rhapsody in Blue in 1924.
- **CDs, too.** Audio CDs play in Music and copy into it as FLAC with their titles; photo and
  data discs open in Files.
- **Laptops looked after.** Battery, brightness keys, deep sleep when the lid closes, touchpads with
  tap and two-finger scrolling, Bluetooth keyboards and mice, and a safe shutdown before the
  battery runs out.
- **Easy at any age.** A bigger pointer that grows when you shake the mouse, one click to open
  things and slower double-clicks, bold text, stronger or dark colours and a magnifier, a
  Bring all windows back button, Undo after deleting, and Show me how: short guides with
  pictures that point at the real buttons.
- **Read to you.** Books, encyclopedia articles and documents read aloud in Solon's own voice,
  made the way 1980s talking computers made theirs, with the sentence shown big as it goes.
- **Kids mode.** A grown-up PIN, only the apps you choose, family files that can't be deleted
  or changed, breaks and a bedtime, Paint stamps, and children's books and encyclopedias.
- **Books to read.** A shelf and a page-turning reader for EPUB e-books that remembers your
  place, with ten classics on a new stick, from Pride and Prejudice to The Wind in the Willows.
- **Wikipedia, offline.** The Encyclopedia reads Kiwix's ZIM files, from the 50,000 best-known
  articles to all of Wikipedia with pictures, with title search and working links.
- **Plug things in.** USB drives and SD cards, Android phones and iPhones, USB printers, and a
  second monitor that simply extends the desktop.
- **Careful with your files.** USB drives are only read unless you ask; deleting goes to a
  recycle bin; backups keep older versions; other systems' partitions are never touched.
- **Something to play.** Neon Grill Pinball and Starbase Breach (both original), Solitaire,
  FreeCell, Mines and Sudoku.
- **Today's hardware, used fully.** Every processor core (a video's pictures decode on a core
  of their own), the processor's floating-point and vector unit, all of the computer's memory,
  Solon's own NVIDIA RTX display driver, and sound through speakers, headphones, monitor
  speakers and USB headsets.
- **Laptops too.** The battery beside the clock (charge, time left, a warning when it runs
  low), read by running the laptop's own firmware code as Windows does, and internal disks
  in every SATA mode laptops ship with (AHCI, RAID and the older ATA/IDE mode).
- **Offline by design.** No network, no accounts, no ads, nothing collected, nothing to update
  from the internet. Updates come on a USB stick.

Everything, app by app: [docs/features.md](docs/features.md).

## Get started

1. Download **`solon.img.xz`** (about 37 MB) from the [latest release](https://github.com/PadenJohnson/SimpleOS/releases/tag/latest).
   It's rebuilt and boot-tested automatically every time the code changes.
2. Write it to a USB stick with [Rufus](https://rufus.ie) (DD image mode) or
   [balenaEtcher](https://etcher.balena.io). This erases the stick; any size works, and 8 GB or
   more leaves room for photos.
3. Start the PC from the stick (the boot menu key at power-on, often F8, F11 or F12). Secure Boot
   can stay on: the first time, approve SimpleOS once in the blue shim screen.

On a **Raspberry Pi 4**, download **`solon-pi.img.xz`** instead and write it to a USB stick the
same way (or with Raspberry Pi Imager): see [docs/raspberry-pi.md](docs/raspberry-pi.md).

Your photos and documents are kept on the stick itself, in a partition of its own. To keep
SimpleOS on the computer for good, open **Disks** and choose **Install Solon here**. The full
walk-through, with what to do if a PC won't start from the stick, is in
[docs/real-pc-guide.md](docs/real-pc-guide.md).

## Hardware

| Part | What works |
|---|---|
| Computers | 64-bit (x86-64) PCs with UEFI (Secure Boot on or off) or an older BIOS, legacy-free ones too; the Raspberry Pi 4 and Pi 400 (64-bit ARM, new: [raspberry-pi.md](docs/raspberry-pi.md)) |
| Processors | Every core is used; on AMD Ryzen and Intel Core, the live clock, temperature and power; Intel's performance and efficiency cores told apart |
| Graphics | Every Intel, AMD and NVIDIA card through the firmware's screen; a second monitor through Solon's own drivers on NVIDIA RTX 30 series cards and on Intel Sandy and Ivy Bridge graphics (HDMI, VGA) |
| Disks | NVMe and SATA drives (also with Intel Rapid Storage: RAID and VMD modes), USB drives and SD card readers (FAT and exFAT) |
| USB | USB 3, USB 2 and USB 1 controllers (every kind), hubs, keyboards and mice, tablets and touch screens, gamepads, Android phones, iPhones and cameras |
| Printers | USB printers that speak IPP (AirPrint), PCL, PCL 6 or PostScript, with their ink levels; scanning photos and documents (glass or document feeder, one or both sides, to Photos or as a PDF) with driverless (eSCL) printer-scanners |
| Sound | HD Audio: speakers, headphones and optical out, and monitor speakers on NVIDIA RTX cards; USB headsets, speakers and headphones (USB Audio Class 1 and 2) |
| Sensors | Motherboard sensors (fans, temperatures and voltages) on Nuvoton NCT67xx, ITE IT86xx/IT87xx and Fintek F718xx chips |
| Network | None, on purpose |

Tried on real hardware so far: an AMD Ryzen 7 5800X on an ASUS ROG STRIX B550-F GAMING WIFI II
with an NVIDIA GeForce RTX 3080 and two monitors. Driver work is followed stage by stage in
[docs/graphics.md](docs/graphics.md) and [docs/hardware.md](docs/hardware.md).

## Building from source

You need Rust (the nightly toolchain is picked automatically from `rust-toolchain.toml`) and
QEMU with OVMF. On Linux, including a Raspberry Pi:

```sh
git clone https://github.com/PadenJohnson/SimpleOS.git
cd SimpleOS
git clone https://github.com/limine-bootloader/limine.git --branch=v9.x-binary --depth=1
./run.sh              # build and run it in a QEMU window
./test.sh --help      # headless tests that drive the mouse and keyboard and take screenshots
tools/make-usb.sh     # build dist/solon.img for a real PC
tools/make-usb.sh --pi  # build dist/solon-pi.img for a Raspberry Pi 4
./test.sh --arm       # the 64-bit ARM build, headless in QEMU's ARM machine
```

On Windows the same scripts end in `.ps1` (`.\run.ps1`, `.\test.ps1`,
`.\tools\make-usb.ps1`). [docs/development.md](docs/development.md) covers testing, boot
options, the host tools and the release hook.

## Repository layout

| Path | What it is |
|---|---|
| [`src/`](src) | The kernel: start-up, drivers, the desktop and every app, in Rust ([a map of it](src/README.md)) |
| [`docs/`](docs) | The feature list, guides for real PCs and for development, driver notes, screenshots |
| [`tools/`](tools) | The USB image builder, a disk image tool, and tests that check Solon's code against FFmpeg and others |
| [`assets/`](assets) | Built-in desktop photos (CC0) and the spelling dictionary |
| [`fonts/`](fonts) | Noto Sans and Noto Serif |
| [`secureboot/`](secureboot) | Secure Boot: shim, MokManager and how they're used |
| [`vendor/acpi/`](vendor/acpi) | The acpi crate (ACPI tables and the AML interpreter) with Solon's fixes ([what changed](vendor/acpi/README.solon.md)) |
| [`samples/`](samples) | Test photos for development |
| `run.sh`, `test.sh` | Run Solon in QEMU, and headless tests (`run.ps1`, `test.ps1` on Windows) |
| `Cargo.toml`, `build.rs`, `linker.ld`, `limine.conf` | The crate, its build script, the kernel's memory layout (`linker-aarch64.ld` for ARM), the boot menu |
| `x86_64-solon.json` | Solon's build target: bare-metal x86-64 with the floating-point and vector unit in use |

## Credits

SimpleOS is built on:

- [Limine](https://github.com/limine-bootloader/limine), the boot loader, and
  [shim](https://github.com/rhboot/shim) for Secure Boot.
- [Noto](https://fonts.google.com/noto) fonts by Google (SIL Open Font License) and
  [SCOWL](http://wordlist.aspell.net/) word lists for spelling.
- Desktop photos released as CC0 by photographers on Wikimedia Commons
  ([credits](assets/wallpapers/CREDITS.md)).
- Demo songs in the public domain from Wikimedia Commons: the United States Marine Band and
  Air Force Band, Musopen, James Brigham (CC0), and Victor recordings by Sergei Rachmaninoff
  (1923) and Paul Whiteman's orchestra with George Gershwin (1924); the list is in
  `tools/make-demo-music.sh` and in CREDITS.txt next to the songs.
- Ten e-books from [Standard Ebooks](https://standardebooks.org), released by them into the
  public domain (CC0); the list is in `tools/get-demo-books.sh` and in CREDITS.txt next to the
  books.
- Small Rust crates: limine, x86_64, spin, linked_list_allocator (for big blocks), zune-jpeg and zune-png,
  jpeg-encoder, miniz_oxide, ruzstd, ttf-parser, noto-sans-mono-bitmap and libm, and Isaac Woods'
  [acpi](https://github.com/rust-osdev/acpi) crate for running laptops' battery code.
- Laptop ACPI tables shared through the [Linux hardware database](https://github.com/linuxhw/ACPI),
  which the battery code is checked against.
- Reference: the [nouveau](https://nouveau.freedesktop.org/) project's work on NVIDIA hardware,
  Linux's drivers for how hardware behaves, and FFmpeg, which every decoder is checked against.

The video in the screenshots is Steamboat Willie (1928), public domain in the United States
since 2024.

## License

SimpleOS is free software under the [GNU General Public License v3.0](LICENSE).
