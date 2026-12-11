<h1 align="center">Theos</h1>

<p align="center">
  <b>A calm, complete computer for the family.</b><br>
  Photos, documents, videos, music and games, with no internet, no accounts and no passwords.<br>
  An operating system written from scratch in Rust for 64-bit PCs and the Raspberry Pi 4 —
  one self-contained program that runs the whole graphical desktop in 256 MB of RAM.
</p>

<p align="center">
  <a href="https://github.com/PadenJohnson/Theos/releases/tag/latest"><img alt="Download the latest USB image" src="https://img.shields.io/badge/download-latest%20USB%20image-2e86de?logo=github"></a>
  <a href="LICENSE"><img alt="License: GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-blue"></a>
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-b7410e?logo=rust">
  <img alt="Runs on 64-bit PCs with UEFI or BIOS, and the Raspberry Pi 4" src="https://img.shields.io/badge/runs%20on-64--bit%20PCs%20%26%20Raspberry%20Pi%204-555">
  <img alt="No internet, on purpose" src="https://img.shields.io/badge/internet-none%2C%20on%20purpose-2a9d8f">
</p>

<p align="center">
  <img src="docs/screenshots/desktop.jpg" width="900" alt="The Theos desktop: a big clock over an autumn photo, and the Applications menu open above the slim dock, both frosted glass with the trees' colours glowing through, the app icons lit">
</p>

Theos began as an operating system for a family computer: somewhere for Grandma to keep
her photos and enjoy them, with nothing to log in to, nothing to download and nothing to
break. Everything stays on the computer, with real tools for photos, documents and videos,
plain enough for anyone, and careful with your files: nothing is changed or deleted without
asking, and a backup is one button. It starts from a USB stick and can be installed on the
PC's own disk. (Until December 2026 it was called SimpleOS, and Solon inside the code;
sticks, installed computers and backups made then go on working.)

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
    <td width="50%"><img src="docs/screenshots/videos.jpg" alt="The Videos app playing Steamboat Willie (1928), at the Podunk Landing scene"><br><b>Videos</b>: Steamboat Willie (1928), played by Theos's own VP9 decoder</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/photos-fix-before.jpg" alt="An old print in the photo editor, shown as it was: faded to brown, with white and black specks of dust and hairs over the sky and trees"><br><b>Fix, before</b>: a faded print with dust and hairs on it (made up for testing from one of the demo photos)</td>
    <td><img src="docs/screenshots/photos-fix.jpg" alt="The same print after the Fix tab: its colours back, the dust and hairs gone, two spots painted over, and the brush's circle over the last hair"><br><b>Fix, after</b>: dust and hairs found and filled, colours brought back, spots painted over and blended in (the ARM build in a virtual machine)</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/writer.jpg" alt="Writer showing a report with a table of contents with dotted lines to page numbers, a table whose last row works out the averages, and two equations with a fraction, subscripts and a power"><br><b>Writer</b>: a report with a table of contents that keeps itself up to date, averages worked out in the table, and equations set as a book prints them</td>
    <td><img src="docs/screenshots/spreadsheets.jpg" alt="Spreadsheets showing a bake sale's takings by month in money format, a bold total row in a box, and a column chart of three series with trend lines, picked, with the chart tools above"><br><b>Spreadsheets</b>: a chart of the takings with trend lines, kept in the Excel file as Excel's own chart</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/search.jpg" alt="The Applications menu with the word garden typed: it finds a Word document, a note, a book and offers to look the word up in the Encyclopedia"><br><b>Find anything</b>: type a word and get apps, documents, songs, people, notes and books</td>
    <td><img src="docs/screenshots/videoeditor.jpg" alt="The Video Editor with three photos, a title and a song on its timeline, and the first photo in the preview"><br><b>Video Editor</b>: photos, clips, titles and music on a timeline, exported as an MP4</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/music.jpg" alt="Music playing Rhapsody in Blue from the Theos Demo Songs, with the album's cover in the player bar"><br><b>Music</b>: songs, albums, playlists and covers, with seven public-domain classics to start</td>
    <td><img src="docs/screenshots/soundedit.jpg" alt="The Sound Editor showing the waveform of Rachmaninoff's 1923 Minute Waltz with a part chosen"><br><b>Sound Editor</b>: trim, fade and even out a song, saved as a copy</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/books.jpg" alt="The Books shelf with picture books and illustrated classics: Peter Rabbit, Mother Goose, the Wizard of Oz, Winnie-the-Pooh and more"><br><b>Books</b>: a shelf of e-books that remembers your place, with ten classics to start</td>
    <td><img src="docs/screenshots/encyclopedia.jpg" alt="The Encyclopedia showing an article about the Moon, with a photo of it and links to other articles"><br><b>Encyclopedia</b>: Wikipedia and children's encyclopedias, with pictures, no internet needed</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/raytraced.jpg" alt="The 3D Viewer showing a gold ring on a floor under a sky, ray traced: soft shadow, the sky and the floor mirrored in the gold"><br><b>3D Viewer, ray traced</b>: a ring as gold, by following light's paths on the processor's cores</td>
    <td><img src="docs/screenshots/editor3d.jpg" alt="The 3D Editor's Rendered view: a red cube, a gold ball mirroring it, a blue glass ring and a small lamp lighting the floor"><br><b>3D Editor</b>: its Rendered view, as Blender has: plastic, gold, glass and a lamp (taken in a slow emulator: a Raspberry Pi 4 traces 4 million rays a second)</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/experiments-ink.jpg" alt="Experiments, Ink: a white dish of water on a wooden table, red, blue, green, yellow and violet ink curling into pairs of whirls in it"><br><b>Experiments, ink</b>: ink stirred into water in a dish, worked out from the equations of flow as you watch and drawn in 3D (the ARM build in a virtual machine on a Raspberry Pi 4)</td>
    <td><img src="docs/screenshots/experiments-pond.jpg" alt="Experiments, Pond: a garden pond ringed with grey stones on a lawn, a pebble's rings spreading over it, its pebbled floor seen through the water"><br><b>Experiments, pond</b>: a pebble's rings on a garden pond, the water drawn by following the light: the sky mirrored as much as Fresnel says, the floor seen through the bending surface</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/experiments-flag.jpg" alt="Experiments, Cloth: a teal, cream and coral flag with a golden sun on a white pole, streaming out in the wind over a lawn, its shadow on the grass"><br><b>Experiments, cloth</b>: a flag of 600 particles and 3,352 links, the wind pressing on it as on a sail, to grab and tear</td>
    <td><img src="docs/screenshots/experiments-mandelbrot.jpg" alt="Experiments, Mandelbrot set: the set as a landscape on a slab, a dark plateau with ridges and spikes running out of it over a blue plain"><br><b>Experiments, Mandelbrot set</b>: as a landscape, each point as high as it took long to escape; click to fly in twice as close</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/calendar.jpg" alt="The Calendar showing November 2026, with Veterans Day and Thanksgiving marked"><br><b>Calendar</b>: holidays, birthdays and events, also shown under the desktop clock</td>
    <td><img src="docs/screenshots/dark.jpg" alt="Music in Dark colours, playing Rhapsody in Blue: light text on dark, with the album cover in its own colours"><br><b>Dark colours</b>: one switch for the whole system; photos and covers keep their own colours</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/settings.jpg" alt="Settings, choosing a desktop background from five nature photos and five colours"><br><b>Settings</b>: plain choices, like the desktop picture</td>
    <td><img src="docs/screenshots/games.jpg" alt="Neon Grill, an original pinball machine in 3D seen from where the player stands: a cabinet with a checkered trim, chrome rails, burger, donut and pie bumpers, a see-through milkshake ramp and a dot-matrix score display"><br><b>Games</b>: Neon Grill, an original pinball machine, plus Solitaire, FreeCell, Mines, Sudoku and a shooter, all in 3D on Theos's own graphics core and physics engine</td>
  </tr>
</table>

## Small and fast

Theos doesn't sit on top of another system. There's no Linux underneath, no C library and
no background services: the kernel, the desktop and all 37 apps are one file to start (one
program, with an engine on top where an app can run as a program of its own; the
Calculator, the games, the Recording Studio, the everyday tools, and the document and
reading apps do). Nothing is installed, nothing runs in the background, and it stays out of
the way. The figures below are
measured, not estimated.

| | |
|---|---|
| **Runs in 256 MB of RAM** | The whole graphical desktop — photos, video, 3D, the lot — boots to a ready desktop in 256 MB (it uses whatever more the computer has for your photos and videos). Below 256 MB it says so and stops; at 768 MB and up there's plenty of room. |
| **One file, 29 MB** | The kernel, every driver, the desktop, 37 apps, every photo, video and sound decoder, the fonts and the spelling dictionary — a single file, nothing to install. |
| **A 113 MB download** | The whole system as a USB image, with seven songs, nineteen books (most with their pictures) and a natural voice already on it. |
| **At the desktop in 2.6 seconds** | From Theos's first instruction to a working desktop on a 2012 laptop (Dell Latitude E6530), 1.7 s of it waiting for USB devices to answer. With no real devices to wait for, a Raspberry Pi 4's processor does it in 0.55 s (in a virtual machine). Every start logs its own time. |
| **Every core** | Work that can be shared is: a job in 16 parts took 80 ms on one core and 10 ms on the eight threads of a 2012 Core i7 laptop. A playing video decodes on a core of its own, so the pointer and the sound never wait for it. |
| **All of the memory, none wasted** | The whole of the computer's memory is one pool (13 GB of the 16 on that laptop), with small blocks handed out in a few instructions. |
| **Quiet when idle** | With nothing to do, the cores sleep in the processor's low-power states between interrupts: on a 2012 laptop left alone with Wi-Fi joined, the first core was in its deepest sleep 96% of the time and the whole processor drew 5.1 W. |
| **Its own decoders, checked** | HEVC, H.264, VP9, MP3, AAC, FLAC and the rest are written for Theos in Rust and compared with FFmpeg picture by picture; lossless sound matches exactly. The VP9 decoder plays 720p at 30 frames a second on a single Raspberry Pi 4 core, and 57 on its four (new: each column of a picture's tiles decoded on a core of its own). |
| **231,000 lines of Rust** | And 32 small libraries (boot protocol, fonts, JPEG and PNG, ACPI). No C code in Theos itself. |
| **Tested before every release** | Each change is built for the PC and the Pi and started in three virtual computers (UEFI, BIOS, Raspberry Pi) before the download is replaced; tools on the host check the decoders, the spreadsheet engine (367 checks), Writer and Spreadsheets themselves (235 checks: every button on screen at four window sizes, and each one used) and the file systems. |

## Highlights

- **Photos at the heart of it.** Every common photo type (JPEG, PNG, iPhone HEIC, WebP, camera
  RAW and more), a Lightroom-style editor, a photo frame and screensaver, and printing in 4x6,
  5x7, Letter and A4. New: paint over a spot, a wire or a stranger and it's covered with a
  matching part of the photo (or, for something big, built up from small pieces that fit),
  blended in so no edge shows; an old print's dust, hairs and faded colours fixed; noise
  reduction for photos taken in poor light; and zooming in to the photo's own pixels. Newer
  still: a page photographed at an angle found and flattened to its true shape, glow and a
  portrait-style background blur, and white balance worked out from the photo. Newest:
  Duplicates finds the same photo stored twice and photos that look alike (made smaller,
  saved again, brightened) and moves the extra copies to the Recycle bin; and one click
  levels a photo's horizon.
- **Everyday documents.** Writer opens and saves Word files, with find and replace, and new:
  equations typed in one line and set as a book prints them, a table of contents that keeps
  itself up to date, headers, footers and page numbers, superscript, line spacing, paper
  size and margins, and sums in tables; Spreadsheets opens and saves Excel files and works
  out 267 functions itself (VLOOKUP, SUMIFS, dates, loans, trend lines and matrices, IRR,
  NORM.DIST, Goal Seek, and new: working days, GCD, SKEW and 90 more, offered as you type a
  formula), and new: charts kept in the Excel file, a fill handle that carries a series on,
  text sizes, borders and frozen rows; PDFs can be filled in, signed and combined; and
  spelling works everywhere you type.
- **Find anything.** Type a word in the Applications menu: apps, documents, photos, songs by
  title or artist, people, notes and books all answer (new: a typing slip is forgiven, so
  "calender" finds the Calendar), and a "Carry on" card on the desktop reopens the book, video
  or document you had open last.
- **3D of its own, ray traced.** A 3D graphics core that follows Vulkan's rules pixel for
  pixel and draws with every processor core, so it needs no graphics driver; and (new) the
  kind of ray tracing graphics cards are sold for, done the same way: acceleration
  structures, a path tracer with metal, glass and lamps under a sky (rays aimed at the lamps
  and the sun, weighed against the bounced ones, as film renderers do), soft shadows and
  light that bounces, cleaned up by the noise filter real-time ray tracing uses. The 3D
  Viewer turns STL and OBJ models round (a big one as a lighter copy with the shape kept)
  and shows them ray traced; the 3D Editor makes and changes them the way Blender does
  (Object and Edit mode, G R S, extrude, subdivide, simplify, undo, a Rendered view) and saves OBJ for other programs and STL for 3D printers. What the core is, and what Vulkan, DirectX and Proton programs
  would still need, is in [docs/3d-graphics.md](docs/3d-graphics.md).
- **Experiments (new), now in 3D.** Each is a little world drawn by Theos's own 3D core:
  stir ink into water in a dish and it curls into whirls as water does, the inks mixing as
  real ink on paper (blue over yellow is green); drop pebbles in a garden pond and watch the
  rings spread, the long waves leading, the water mirroring the sky and bending the light to
  the pebbles as real water does; let a few thousand drops of water go in a glass tank and
  tip it, or the same tank with the water worked out as its surface, waves under real gravity
  (new); stand on a beach as the waves break and run up the sand, with the sea worked out
  either as games draw it or as the shallow-water equations say, at four times of day
  (new); pull a flag about in the wind (and tear it), swing ropes, throw solid jelly that
  keeps its volume; grow a leopard's spots and a zebra's stripes on a ball; fly over the
  Mandelbrot set as a landscape; throw planets into orbits tipped as the real ones are; pour
  sand and water into a sandbox; and, on Theos's own physics engine, pull apart a tower of
  wooden blocks, topple a curve of dominoes, load a hinged bridge and set Newton's cradle
  going. All worked out from the equations as you watch; four can be the screensaver.
- **The everyday things.** A Calendar with reminders, a Clock with alarms, a kitchen timer and a
  stopwatch, Contacts with everyone's birthdays, and Notes that save themselves.
- **Record your screen** (new). The Recording Studio, laid out like OBS: scenes with the
  screen, a window, the camera in a corner, titles; the microphone and the computer's own
  sound with level meters; Ctrl+Alt+R from anywhere. Saved as MP4 in Videos, never streamed.
- **Videos from phones, cameras and DVDs.** H.264, HEVC, VP9, MPEG-2 and more, with sound, all
  decoded by Theos itself and checked against FFmpeg; home-made DVDs play straight from the
  drive; and a video editor that puts photos, clips, titles and any of your songs on a
  timeline and makes MP4s.
- **Music, with seven classics to start.** A music player for MP3, M4A (AAC and Apple
  Lossless), FLAC, Ogg, Opus, WAV and AIFF with albums, covers, playlists, Play next,
  shuffle and repeat, speed (slower or faster at the same pitch) and the sound's spectrum
  moving as it plays, and a Sound Editor to trim, fade and even out songs, take hiss out, mend
  an old record's clicks, and make them slower, faster, higher or lower. For everything Theos
  plays: bass, treble, clearer voices and evening out loud and quiet (new). A new stick comes
  with public-domain recordings, from Joplin's The Entertainer to Gershwin himself playing
  Rhapsody in Blue in 1924.
- **CDs, too.** Audio CDs play in Music and copy into it as FLAC with their titles; photo and
  data discs open in Files.
- **ZIP files and keyboards from 40 countries** (new). Files unpacks ZIP archives into a
  folder and makes them. The keys type what a German, French, Spanish, Russian or Greek
  keyboard says (40 layouts, with AltGr and accent keys), and Alt+Shift switches between two.
- **Hibernate, and one app failing alone** (new). Hibernate saves everything that's open to
  Theos storage and switches the computer off completely; the next start carries on where
  you were, unsaved document and all (works in the test emulator; on a real laptop it came
  back but with a dark screen, which is mended and still to be seen there). And an app that trips or stops answering is closed by itself, with a notice, where
  before any mistake anywhere stopped the whole computer: Theos is still one small program,
  it just has somewhere to go back to now.
- **Apps that run separately, on an engine of their own** (new). Theos is now a hybrid: one
  program for everything that has to work together, and an engine above it where an app
  is a program of its own, with its own memory and none of Theos's, as on Windows, macOS
  and Linux. Each runs alongside the desktop on a core of its own and can share its work
  out over all of them; whatever goes wrong in it, only it is closed, and all its memory
  is back at once. The Calculator, all six games, the Recording Studio, Experiments, Show
  me how, Mail, the Camera, the Voice Recorder, the Clock, the Calendar, Notes, Contacts,
  Writer, PDF, the Text Editor, Paint, Spreadsheets, Books, the Encyclopedia, Music, the
  Sound Editor, the Video Editor, Photos, Photo Frame, Videos, the 3D Viewer and the 3D Editor run on it (every app; Theos's own tools stay in it), unchanged to look at and use; each
  gets only what it needs (the studio alone sees the screen; the apps that open files may
  use your files, the document apps your printers, the Camera the camera, the Recorder the
  microphone). Works in the test emulator; not yet tried on a real computer.
- **Laptops looked after.** Battery, brightness keys, deep sleep when the lid closes, touchpads with
  tap and two-finger scrolling (new: the pointer holds still under a resting finger), Bluetooth keyboards, mice, headphones and speakers, and a safe shutdown before the
  battery runs out.
- **A modern look that stays familiar** (new). The same windows, dock and menus, drawn
  with light: frosted glass that lets the desktop's colours glow through, soft shadows from
  a light above, icons lit like cushions, and windows and menus that fade in rather than
  pop up. New: lists glide when you scroll, a Night light warms the screen in the evening
  (or from sunset to sunrise in your town, worked out offline, like the Clock's and the Calendar's sunrise, sunset and moon),
  and the highlight colour can come from your background picture.
- **Easy at any age.** A bigger pointer that grows when you shake the mouse, one click to open
  things and slower double-clicks, bold text, larger text and icons drawn sharp at the
  screen's own pixels (new), stronger or dark colours (with photos left in
  their own) and a magnifier, a Bring all windows back button, Undo after deleting, and Show
  me how: short guides with pictures that point at the real buttons.
- **Read to you.** Books, encyclopedia articles and documents read aloud in a natural voice
  (a Piper neural voice that Theos runs itself on the processor's cores, offline, each
  sentence made while the last one plays), with the sentence shown big as it goes. Without
  one, Theos's own 1980s-style voice reads instead.
- **Kids mode.** A grown-up PIN, only the apps you choose, family files that can't be deleted
  or changed, breaks and a bedtime, Paint stamps, and children's books and encyclopedias.
- **Books to read.** A shelf and a page-turning reader for EPUB e-books that remembers your
  place, with nineteen books on a new stick, most with their pictures: Peter Rabbit, Mother
  Goose, Winnie-the-Pooh, the Wizard of Oz with Denslow's pictures, Treasure Island and more.
  New: pages set as a printed book is, justified with even spaces and hyphens where they help.
- **Wikipedia, offline.** The Encyclopedia reads Kiwix's ZIM files, from the 50,000 best-known
  articles to all of Wikipedia with pictures, with title search and working links.
- **Email, offline** (new). Mail opens the `.eml` and `.mbox` files your email program saves,
  brought over on a USB stick — read your messages and save their attachments, with nothing
  ever sent and no internet needed.
- **Plug things in.** USB drives and SD cards, Android phones and iPhones, USB printers, and a
  second monitor that simply extends the desktop.
- **Careful with your files.** USB drives are only read unless you ask; deleting goes to a
  recycle bin; backups keep older versions; other systems' partitions are never touched.
- **Catches fake USB sticks** (new). Disks' "Check real size" tells in about a minute whether
  a stick or memory card really holds what it says — the fakes sold as 256 GB that keep 8 lose
  whatever is saved past that — without touching the files on it, and can set a fake up at its
  real size so it's safe to use.
- **Something to play.** Neon Grill Pinball and Starbase Breach (both original), Solitaire,
  FreeCell, Mines and Sudoku. New: all six are in three dimensions: the pinball machine,
  the card tables, the boards and the shooter's decks and robots are solid things drawn by
  Theos's own 3D graphics core, and what flies
  about in them (cards when you win, tiles when a mine goes off) is moved by Theos's own
  physics engine, which also lets you drop and tumble things in the 3D Editor. New: the
  pinball is a physical machine in three dimensions: a steel ball that rolls and spins on a
  leaning playfield, a ramp it really has to climb (a weak shot rolls back down), a spinner
  and a gate on hinges, drop targets that sink, a plunger that strikes, a nudge, and a view
  of the whole machine with its lit backbox.
- **Today's hardware, used fully.** Every processor core (a video's pictures decode on a core
  of their own), the processor's floating-point and vector unit, all of the computer's memory,
  Theos's own NVIDIA RTX display driver, and sound through speakers, headphones, monitor
  speakers and USB headsets.
- **Laptops too.** The battery beside the clock (charge, time left, a warning when it runs
  low), read by running the laptop's own firmware code as Windows does, and internal disks
  in every SATA mode laptops ship with (AHCI, RAID and the older ATA/IDE mode). Disks that
  make up a RAID volume are put back together into one.
- **Offline by design.** No internet, no accounts, no ads, nothing collected, nothing to update
  from the internet. Updates come on a USB stick.
- **Network printers, and still no internet** (new). Switch on "Find network printers" and
  Theos finds the printers and scanners on your home network, by cable or by **Wi-Fi**
  (WPA2 done entirely in Theos; the first radio driver, Intel's Centrino 6205, joined a home
  network and got an address on a Dell Latitude E6530 the first time it ran), and
  prints and scans with them as it does over USB. It talks to the house and nothing else: it
  never learns where the router leads, refuses any address that isn't on its own link,
  listens for nothing, and is off until you turn it on. How that's built:
  [docs/network.md](docs/network.md).
- **Everyone their own desktop** (new). Each person in the family gets a name, a picture (a
  colour, or one of their photos) and their own background, text size, colours, voice and
  kids mode, and their own notes, contacts, calendar, favourite photos, playlists and places
  in books; "Who's using the computer?" greets them at start, with a PIN if they want one,
  asked again after sleep.

Everything, app by app: [docs/features.md](docs/features.md).

## Get started

1. Download **`theos.img.xz`** (about 113 MB) from the [latest release](https://github.com/PadenJohnson/Theos/releases/tag/latest).
   It's rebuilt and boot-tested automatically every time the code changes.
2. Write it to a USB stick with [Rufus](https://rufus.ie) (DD image mode) or
   [balenaEtcher](https://etcher.balena.io). This erases the stick; any size works, and 8 GB or
   more leaves room for photos.
3. Start the PC from the stick (the boot menu key at power-on, often F8, F11 or F12). Secure Boot
   can stay on: the first time, approve Theos once in the blue shim screen.

On a **Raspberry Pi 4**, download **`theos-pi.img.xz`** instead and write it to a USB stick the
same way (or with Raspberry Pi Imager): see [docs/raspberry-pi.md](docs/raspberry-pi.md).

For the family there's a separate download, the **Theos Family Pack**
(`theos-family-pack.zip`, 1 GB, in [its own release](https://github.com/PadenJohnson/Theos/releases/tag/family-pack)):
25 cartoons and short films (Steamboat Willie, Felix the Cat, Popeye, Superman...), 29 songs
and pieces of music, 26 photos and 25 picture books, all in the public domain. Copy its
folders onto a USB stick and plug it in: Videos, Music and Books show what's on it.

Your photos and documents are kept on the stick itself, in a partition of its own. To keep
Theos on the computer for good, open **Disks** and choose **Install Theos here**. The full
walk-through, with what to do if a PC won't start from the stick, is in
[docs/real-pc-guide.md](docs/real-pc-guide.md).

## Hardware

| Part | What works |
|---|---|
| Computers | 64-bit (x86-64) PCs with UEFI (Secure Boot on or off; 32-bit UEFI too, Secure Boot off) or an older BIOS, legacy-free ones too; the Raspberry Pi 4 and Pi 400 (64-bit ARM, new: [raspberry-pi.md](docs/raspberry-pi.md)) |
| Processors | Any 64-bit one, every core used; on AMD Ryzen and Intel Core, the live clock, temperature and power (temperature on older AMD, VIA and Zhaoxin); Intel's performance and efficiency cores told apart. New: the timer no longer ticks when nothing happens (in the test emulator 775 wake-ups a minute instead of 6,000; on a Latitude E6530 with Wi-Fi and a USB mouse 2,123), and the processor's speed follows the work (Intel from 2008, AMD from 2009; on a Latitude E6530 the boost now comes in, 3.5 GHz where it ran at 2.7; the other kinds not yet tried on a real PC) |
| Graphics | Every Intel, AMD and NVIDIA card through the firmware's screen; a second monitor through Theos's own drivers on NVIDIA RTX 30 series cards and on Intel graphics from Sandy Bridge to Comet Lake, 2011-2020 (HDMI; VGA on the oldest). New: on Sandy and Ivy Bridge chips the graphics chip's own blitter puts the desktop on the screen (works on a Latitude E6530: 2,340 MB/s), and on Ivy Bridge its video engine decodes H.264 (its start-up test passes there; a whole film is still to be tried); each is used only after it passes a test at start-up, and every video's first pictures are checked against Theos's own decoder; videos go on the display's overlay plane (it showed a film there, with about 2 W less drawn), and the chip's render engine, for the desktop shown enlarged and the 3D Viewer's models, passes its start-up tests there (those two uses are still to be seen on it) |
| Disks | NVMe and SATA drives (also with Intel Rapid Storage: RAID and VMD modes), USB drives and card readers with several slots (FAT, exFAT, and new: Linux's ext2/3/4 and the Mac's HFS+, which Files and Backup add copies to; Windows' NTFS is read, never written; BitLocker drives unlocked with their recovery key or password) |
| Deleted photos | Found on camera cards and USB sticks, also after formatting, and copied into Photos (new) |
| RAID | Intel Rapid Storage volumes (RAID 0, 1, 5, 10) and Linux's software RAID (linear, RAID 0, 1, 4, 5, 6, 10), put back together and read, also with a disk missing; Theos storage on an Intel RAID 0, 1 or 10 volume (new) |
| USB | USB 3, USB 2 and USB 1 controllers (every kind), hubs, keyboards and mice, tablets and touch screens, gamepads, Android phones, iPhones and cameras |
| Printers | USB printers that speak IPP (AirPrint), PCL, PCL 6 or PostScript, with their ink levels; scanning photos and documents (glass or document feeder, one or both sides, to Photos or as a PDF) with driverless (eSCL) printer-scanners; new: the same printers and scanners over the local network (driverless IPP, eSCL, or data straight to port 9100), found by themselves |
| Network | Only the local one, for printers and scanners (never the internet): Intel wired cards (e1000 and e1000e families, and those built into Intel chipsets) and Realtek RTL8111/8168/8169/810x/8125, by cable to the router or straight to a printer; Wi-Fi with Intel's Centrino Advanced-N 6205 (works on a Latitude E6530), 6200 and Ultimate-N 6300 (firmware on the stick). Other Wi-Fi radios aren't driven yet: Theos names the one it finds |
| Sound | HD Audio: speakers, headphones and optical out, and monitor speakers on NVIDIA RTX cards; USB headsets, speakers and headphones (USB Audio Class 1 and 2) |
| Sensors | Motherboard sensors (fans, temperatures and voltages) on Nuvoton NCT67xx and NCT668x, Winbond W83627/W83667, ITE IT86xx/IT87xx and Fintek F718xx chips |
| Network | None, on purpose |

Tried on real hardware so far: an AMD Ryzen 7 5800X on an ASUS ROG STRIX B550-F GAMING WIFI II
with an NVIDIA GeForce RTX 3080 and two monitors, and a 2012 Dell Latitude E6530 laptop (Core
i7-3740QM, Intel graphics, a second monitor on its VGA socket). Driver work is followed stage by stage in
[docs/graphics.md](docs/graphics.md) and [docs/hardware.md](docs/hardware.md).

## Building from source

You need Rust (the nightly toolchain is picked automatically from `rust-toolchain.toml`) and
QEMU with OVMF. On Linux, including a Raspberry Pi:

```sh
git clone https://github.com/PadenJohnson/Theos.git
cd Theos
git clone https://github.com/limine-bootloader/limine.git --branch=v9.x-binary --depth=1
./run.sh              # build and run it in a QEMU window
./test.sh --help      # headless tests that drive the mouse and keyboard and take screenshots
tools/make-usb.sh     # build dist/theos.img for a real PC
tools/make-usb.sh --pi  # build dist/theos-pi.img for a Raspberry Pi 4
./test.sh --arm       # the 64-bit ARM build, headless in QEMU's ARM machine
```

On Windows the same scripts end in `.ps1` (`.\run.ps1`, `.\test.ps1`,
`.\tools\make-usb.ps1`). [docs/development.md](docs/development.md) covers testing, boot
options, the host tools and the release hook.

## Repository layout

| Path | What it is |
|---|---|
| [`src/`](src) | The kernel: start-up, drivers, the desktop and the built-in apps, in Rust ([a map of it](src/README.md)) |
| [`apps/`](apps) | Apps that run separately from the kernel, as programs of their own (the Calculator, the games, the Recording Studio, the everyday tools, the document and reading apps, and the media apps), and the library they're built with |
| [`docs/`](docs) | The feature list, guides for real PCs and for development, driver notes, screenshots |
| [`tools/`](tools) | The USB image builder, a disk image tool, and tests that check Theos's code against FFmpeg and others |
| [`assets/`](assets) | Built-in desktop photos (CC0) and the spelling dictionary |
| [`fonts/`](fonts) | Noto Sans and Noto Serif |
| [`secureboot/`](secureboot) | Secure Boot: shim, MokManager and how they're used |
| [`vendor/acpi/`](vendor/acpi) | The acpi crate (ACPI tables and the AML interpreter) with Theos's fixes ([what changed](vendor/acpi/README.theos.md)) |
| [`samples/`](samples) | Test photos for development |
| `run.sh`, `test.sh` | Run Theos in QEMU, and headless tests (`run.ps1`, `test.ps1` on Windows) |
| `Cargo.toml`, `build.rs`, `linker.ld`, `limine.conf` | The crate, its build script, the kernel's memory layout (`linker-aarch64.ld` for ARM), the boot menu |
| `x86_64-theos.json` | Theos's build target: bare-metal x86-64 with the floating-point and vector unit in use |

## Credits

Theos is built on:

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

## License

Theos is free software under the [GNU General Public License v3.0](LICENSE).
