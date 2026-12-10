# src: the Solon kernel

All of SimpleOS is one Rust program running on the bare machine (`no_std`, Solon's own target
`x86_64-solon.json`: bare-metal x86-64 with the floating-point and vector unit in use; or Rust's
`aarch64-unknown-none` for 64-bit ARM, the Raspberry Pi 4). [Limine](https://github.com/limine-bootloader/limine) loads it;
`main.rs` sets the PC up and then runs the desktop's main loop, which polls the drivers between
frames. There are no processes, no system calls and no network. Every file starts with a short
summary of what it does.

## Start-up and the machine

| File | What it is |
|---|---|
| `main.rs` | The entry point: memory, interrupts, screens, drivers and settings, then the desktop's main loop |
| `bootscreen.rs` | The screen while Solon starts: a sunrise, the progress bar (kept moving by another core) and what's happening |
| `memory.rs` | The kernel heap (all of the largest memory region, with quick lists for small blocks), DMA buffers, and mapping device registers |
| `interrupts.rs` | GDT, IDT, the interrupt controllers (I/O APIC, or the old 8259) and the 100 Hz timer (local APIC, or the old PIT) |
| `smp.rs` | The other processor cores: shared jobs (decoding, drawing) and background tasks (a video's pictures), handed out the same way on the PC and on ARM; then the PC's own part (cores started, waiting in MONITOR/MWAIT, or halted and woken by interrupt where the processor has no MWAIT, stopped and started around deep sleep) |
| `cpu.rs`, `smbios.rs`, `hwmon.rs` | The processor (AMD and Intel: clocks, temperature, power, core types), the motherboard's description, and its sensor chip (Nuvoton, Winbond, ITE, Fintek) (Settings > This PC) |
| `pci.rs`, `power.rs`, `rtc.rs` | The PCI bus, ACPI power off and restart, the real-time clock |
| `aml.rs`, `battery.rs` | A laptop's battery and charger: the firmware's ACPI code run on a worker core (the embedded controller, a guard against panics), and what the batteries say |
| `serial.rs`, `crash.rs` | The log (serial port and on screen with F12) and the crash screen |
| `port.rs`, `mmio.rs` | I/O ports (PCs; on ARM they read as nothing) and mapping device registers and video memory on PCs |
| `firmware.rs` | What the ACPI tables say early at start: the interrupt controllers and reference clocks (PCs); the serial port, PCI and PSCI (ARM) |
| `arch/aarch64/` | 64-bit ARM's own `interrupts`, `cpu`, `sleep` and `mmio` (used instead of the PC's files), `smp`: only how ARM's cores are started and sleep (the work is handed out by `smp.rs` on both), and `user`: how an app that runs separately is let go at EL0 and comes back (the rest is `user.rs` on both) |

## Screens and drawing

| File | What it is |
|---|---|
| `edid.rs` | What a monitor says about itself: every timing it offers with its refresh rate (detailed timings, CTA modes, standard ones by DMT or CVT), and the one to light it with at a refresh rate (Settings > Display), for the Intel and NVIDIA drivers; kernel-free so `tools/nvtest` checks it |
| `screen.rs`, `display.rs` | Putting the desktop on each screen (only what changed, found once a turn as a map of tiles that the second monitor and the Recording Studio share: `math::diff`), resolutions and monitors |
| `gpu.rs`, `nvidia/` | Graphics cards; the NVIDIA driver that lights a second monitor and sends sound to monitors; a laptop's second, older NVIDIA chip: started from its VBIOS, its sockets read (`optimus.rs`), and its HDMI monitor lit with the older display engine and BAR1 (`evo.rs`; its command buffer kept in video memory) |
| `gfx.rs`, `font.rs`, `raster.rs` | The drawing surface (with frosted glass and two-layer shadows: `Canvas::glass`, `Canvas::elevation`), Noto text and anti-aliased outlines |
| `icons.rs`, `cursor.rs`, `wallpaper.rs`, `scrollbar.rs` | App icons (lit as cushions, each worked out once), the pointer (the arrow, and the double arrows for resizing windows), desktop pictures, scroll bars |

## Input, USB and disks

| File | What it is |
|---|---|
| `ps2.rs`, `keys.rs`, `textfield.rs` | Keyboard and mouse, keys for the editors, one-line text boxes |
| `hc.rs`, `xhci.rs`, `ehci.rs`, `uhci.rs`, `ohci.rs`, `usb.rs` | USB 3, USB 2 and USB 1 controllers, devices, hubs, keyboards and mice |
| `hid.rs` | Other USB input from HID report descriptors: tablets, touch screens, media keys, gamepads; Xbox 360-style controllers |
| `msc.rs`, `phone.rs`, `usbprint.rs`, `usbaudio.rs` | USB drives, phones and cameras (MTP/PTP), printers, sound devices |
| `scan.rs` | Scanning with driverless (eSCL) printer-scanners over the printer's USB connection, and a pretend scanner |
| `ahci.rs`, `ide.rs`, `nvme.rs`, `vmd.rs`, `disk.rs`, `fs/` | SATA (AHCI and RAID mode, or IDE mode) and NVMe disks (also behind Intel VMD), partition tables, FAT and exFAT, NTFS (read-only), and the CD/DVD file systems (ISO 9660 and Joliet; audio CD tracks as WAV files) |
| `fs/ext4.rs`, `fs/hfsplus.rs`, `fs/bitlocker.rs` | Linux's ext2/3/4 and the Mac's HFS+ read, and BitLocker volumes unlocked with their recovery key, password or key file (AES-XTS, AES-CBC, Elephant; Solon's own AES and SHA-256) |
| `fs/ext4w.rs`, `fs/hfsw.rs`, `fs/hfs_tables.rs` | Adding files and folders to ext2/3/4 and HFS+ drives, whole or a piece at a time: ext4's bitmaps, checksums, extents and folder indexes (split as Linux splits them); HFS+'s catalog B-tree (nodes split, the tree and the catalog file grown), allocation bitmap and both volume headers, names decomposed and ordered as a Mac does (tables made by `tools/hfs-tables`) |
| `recover.rs` | Finding deleted photos and videos on FAT and exFAT cards and sticks (deleted entries, put back together when they're in pieces; then free space searched, raw camera files too) and on Windows (NTFS) drives (deleted records in the Master File Table whose clusters are still free, then free space searched as well), for Disks |
| `drivecheck.rs` | Checking that a USB stick or card is really as big as it says: test marks in a few hundred places in its empty space, read back twice, looked for at the places a fake would also put them, and what was there put back; verdicts genuine, fake (and its real size), or worn |
| `raid.rs` | RAID volumes put back together from their disks: Intel Rapid Storage (RAID 0, 1, 5, 10, Matrix RAID) and Linux md (0.90 and 1.x superblocks; linear, RAID 0, 1, 4, 5, 6, 10); reading around a missing disk; writing to healthy Intel RAID 0, 1 and 10 with the dirty mark Rapid Storage uses |
| `library.rs`, `install.rs`, `update.rs`, `backup.rs` | Solon storage, installing, updating from USB, backups |
| `hda.rs` | Sound: HD Audio controllers, the computer's jacks and the monitors |

## The desktop and its apps

| File | What it is |
|---|---|
| `desktop.rs` | Windows (moved, resized by any edge or corner, maximized), the taskbar on every screen, menus, the clock and wallpaper |
| `settings.rs`, `settingsui.rs` | Saved settings and the Settings window |
| `people.rs` | The people who use the computer: their names, pictures (a colour, or a photo kept as `People-<n>.png`) and PINs (People.txt), which of the library's files are each person's own (`own_file`: Notes-2.txt and so on), "Who's using the computer?" (at start and after sleep for a PIN), and adding someone |
| `edit.rs`, `retouch.rs`, `frame.rs`, `import.rs` | Photos (with Duplicates: copies and look-alikes), the photo editor (zoom; its Fix tab's spots, dust and faded colours, and noise reduction, in `retouch.rs`, kernel-free), Photo Frame and the screensaver, Import (the Photos app and its editor's window run separately, `../apps/media`; Photo Frame's window in `../apps/tools`; the slideshow and screensavers are here) |
| `holidays.rs` | Holidays by country (seventeen countries' rules, Orthodox Easter, substitute days), for the Calendar; kernel-free so `tools/mathtest` checks it |
| `places.rs` | About 120 towns with their latitude, longitude, time zone and summer-time rule (Settings > Date & time's "Where you are"), and today's sun and moon in the town's own time for the Clock, the Calendar and Night light |
| `net/`, `lan.rs`, `e1000.rs`, `rtl8169.rs` | The local network: printers and scanners in the house, never the internet. `net/mod.rs` is the rule (only this link: no gateway learnt, far addresses refused, hop limit 1, nothing listening, no IPv6) with ARP, IPv4, UDP, DHCP and link-local addresses; `net/tcp.rs` connections opened from here; `net/mdns.rs` finding printers by asking the link. `lan.rs` is the kernel's side (the card or the Wi-Fi, the switch, saved Wi-Fi networks, network printers and scanners over HTTP); `e1000.rs` Intel's wired cards, `rtl8169.rs` Realtek's |
| `wifi/`, `iwl.rs` | Wi-Fi as another link for the local network. `wifi/sta.rs` the station (looking round, joining, the WPA2 handshakes, CCMP), `wifi/crypto.rs` SHA-1, HMAC, PBKDF2, the key expansion, AES, key wrap and CCMP, `wifi/frame.rs` 802.11 frames and beacons; `iwl.rs` the radio driver for Intel's Centrino Advanced-N 6205, 6200 and Ultimate-N 6300 (firmware loading, calibration, tuning, frames in and out) |
| `files.rs`, `diskmgr.rs` | Files and Disks |
| `movie.rs`, `videoplane.rs` | The media files' helpers the kernel shares with `../apps/media` (song, video or cover picture, reading a file from wherever it is, the files the boot loader loaded, the Video Editor's project and coder), and a video's picture converted and scaled for the screen on every core (for Videos' pictures, which it hands to Solon, where the overlay plane can't take them; the Video Editor's previews). Videos itself runs separately now: `../apps/media/src/videos.rs` |
| `soundfx.rs` | How everything sounds: bass, treble, clearer voices and evening out (Settings > Sound), on the way to the speakers |
| `tlsf.rs` | The heap's big blocks: a two-level segregated fit allocator (constant time, little waste), kernel-free so `tools/heaptest` checks it |
| `graphicstest.rs` | Boot option `selftest=graphics`: the graphics mathematics with this processor's vector instructions, and where Solon uses it (a PDF's joins, the photo editor's page, glow, blur and white balance, a highlight colour) |
| (Music, the Sound Editor, the Video Editor, Photos) | Run separately now: `../apps/media` (`music.rs`: songs, albums, artists and the player; `soundedit.rs`; `movieui.rs`: the Video Editor; `cdcopy.rs`: copying audio CDs into Music as FLAC; `photosui.rs`, `editor.rs`, `printui.rs`: Photos, its editor and print dialog); `photos.rs` here keeps where a file's bytes come from, `edit.rs` and `retouch.rs` the editor's steps (built in there too) |
| `calendar.rs` | The Calendar: its events, reminders, today's lines and birthdays, which the desktop uses; its window runs separately, built into `../apps/tools` with `clock.rs`, `notes.rs` and `contacts.rs` (the alarms, notes and people the desktop reads too) |
| `g3d/` | The 3D graphics core (Vulkan's rules, drawn by every processor core: vertex stage, clipping, rasterizer for triangles, lines and points, depth, blending, textures with mip levels and anisotropic filtering, a floating-point attachment; ray tracing as Vulkan shapes it in `g3d/rt.rs`: bottom- and top-level acceleration structures, watertight ray queries; physically based materials, the sky and the surface model in `g3d/pbr.rs`; the path tracer and its progressive picture in `g3d/path.rs`; developing light into a picture, the noise filter, glow and averaged pictures in `g3d/post.rs`; STL and OBJ models; editable meshes with extrude, subdivide, merge in `g3d/poly.rs`; simplifying meshes with quadric error metrics in `g3d/simplify.rs`; the stage the games and the Experiments are drawn on in `g3d/stage.rs` (a camera over a table, a lamp, meshes, many things as one draw call, shadows each darkening a spot once, smooth edges at rest, the pointer's place); lamps aimed at and multiple importance sampling in `g3d/path.rs`), built into the apps that draw in 3D; the 3D Viewer (with Ray traced, and a lighter copy of a big model while it turns) and the Blender-like 3D Editor (with Rendered and Simplify) run separately now: `../apps/models` |
| `math/` | The mathematics core shared by the 3D core, the voice and the rest, free of the kernel: four numbers at once in the vector registers (`f4`), spreading work over the cores (`par`), quick sines and cosines of a fraction of a turn (`trig`), scrambled Sobol numbers and a plain random hash (`seq`), spherical harmonics (`sh`); Poisson's equation by multigrid, between walls and inside a region of any shape (`poisson`), a fluid that can't be squeezed (`fluid`: Stable Fluids on a staggered grid), the FFT of a line or a grid and cosine series (`fft`), a pond's waves with water's own dispersion (`wave`), the 8x8 cosine transform and noise taken out with it (`dct`), a hole filled from patches that fit (`patch`: PatchMatch), neighbours found in cells (`grid`), particles and links (`pbd`: XPBD) and a liquid of drops (`pbf`), reaction and diffusion (`rd`), the Mandelbrot set (`fractal`), gravity by leapfrog (`orbit`), sound's filters, loudness, leveller, limiter and rate change (`audio`), spectra and noise reduction (`spectral`), slower or faster at the same pitch (`stretch`), an old record's clicks mended (`restore`), colour (`colour`: sRGB and linear light, OKLab, a light's temperature and tint, white balance, a picture's main colours), blur of any size for the same cost (`blur`), resizing, perspective and finding a page (`resize`), curves and strokes with their joins (`curve`), easing and springs (`motion`), round numbers for a chart's axis (`scale`), pixels mixed exactly and four at a time (`px`), what changed between two pictures (`diff`), the sun and the moon for a date and place (`sun`), one random-number generator (`rand`), every checksum and hash (`check`: CRC-32, CRC-32C, CRC-16, FNV-1a, XXH64, SHA-256), photos that look alike (`similar`), linear algebra (`linalg`: LU, Cholesky, least squares by QR, fits), smoothing what's measured (`smooth`: the 1€ filter, a wobble margin, averages over time, a rate and the time left), rigid bodies, the physics engine (`rigid` in the plane: circles, convex polygons and capsules, contacts with friction and bounce, pins, rods and ropes, sleeping; `rigid3` in space: balls and convex solids of any points; `contact`: the rules of touching both go by, as one problem; `laws`: momentum, turning's momentum and energy added up and watched, and a brake for energy that came from nowhere), typing slips forgiven (`fuzzy`), roots and the distributions (`solve`, `stats`), AES by tables or the processor's instructions (`aes`), a photo's lean (`hough`), hyphenation and line breaking (`hyphen`, `linebreak`) |
| `sim/`, `lab.rs` | The Experiments app (run separately, built into `../apps/tools`; the kernel keeps four of them as screensavers), each experiment a little world drawn in 3D on the stage (`g3d/stage.rs`; what they share in `sim/view.rs`): ink stirred in water in a dish (`sim/ink.rs`; flat for the screensaver), a garden pond whose water is drawn by following the light (`sim/pond.rs`: Fresnel, Snell, caustics), water in a narrow glass tank (`liquid.rs`), a flag in the wind, ropes and solid jellies (`cloth.rs`), animals' coats grown on a ball (`patterns.rs`, `math::rd::OnSurface`), the Mandelbrot set as a landscape (`mandel.rs`), planets in tipped orbits (`planets.rs`), a sandbox of little cubes (`sand.rs`) and blocks and balls (`blocks.rs`, on the 3D physics engine `math::rigid3`): kernel-free scenes on the mathematics core behind `sim::Scene`; `lab.rs` is the app's window (a list down the left) and four of them as screensavers |
| `clock.rs`, `contacts.rs`, `notes.rs`, `textarea.rs` | Clock (alarms, timer, stopwatch), Contacts (vCard), Notes, and the several-line text box Notes and Contacts type in (their windows run separately, in `../apps/tools`; the desktop keeps reading their files: the alarms ring with the Clock closed, the search finds notes and people) |
| `html.rs` | Reading HTML (books, articles, email), for the separate apps that show it: built into `../apps/docs` and `../apps/tools`, not the kernel |
| `hibernate.rs` | Hibernation (PCs): the pages in use copied aside behind `sleep::checkpoint`, written into a file kept in Solon storage, and put back by the next start through a few instructions in a page of their own, which then jump to deep sleep's wake-up |
| (the Recording Studio) | Runs separately now, the only program with the rights to the screen, the sound coming in and the camera: `../apps/studio` (`studio.rs`: scenes, the preview, the sound mixed, saving into Videos > Recordings; `studiorec.rs`: the pictures made and coded as H.264 in bands on every core), with this folder's `video/` encoders and `textfield.rs` built in |
| `apps.rs` | The apps there are and what Solon knows about each (name, what it's for, the smallest its window can be), one list for the desktop and the separate apps |
| `user.rs`, `appabi.rs` | The app engine: apps that run separately, as programs of their own (`../apps`), alongside the desktop on the other cores. `user.rs`: what each program may do (`Program`: memory, files), an address space and the lowest privilege for each (ring 3 on a PC, in this file; EL0 on ARM, in `arch/aarch64/user.rs`), each core's own place for running apps, the program loader, Solon's fonts shown read-only to every app, the calls an app makes and every check on them, its turns handed to a free core (timed turns on the first core only with one core), work it spreads over every core, frames, sound, files done on the first core (and with the files right, the person's files by handles the kernel keeps for each app: `Files`), what only the desktop can do for an app (notices, opening apps, pointing at something, reading aloud, photos kept in Photos), an app that stops answering stopped, and `Hosted`, which is such an app as the desktop sees it. `appabi.rs`: the calls, events and where an app's memory is, the one file both sides compile |
| `guard.rs` | One piece failing without the rest: `run` notes where it was called from, a panic or processor fault inside comes back there, and the timer abandons watched work that doesn't answer for 20 seconds. The desktop puts each app's turn behind it |
| `keys.rs`, `keymaps.rs` | Scancodes into keys by the keyboard layout chosen (40 layouts made from xkeyboard-config by `tools/make-keymaps.py`): Shift, AltGr, accents that wait for their letter, a second layout on Alt+Shift; and the clipboard |
| `sleep.rs`, `intel.rs` | Deep sleep (S3): the wake-up code and the processor's state; Intel graphics: the chip, its outputs, monitors and the panel after sleep |
| `intelgt.rs`, `intelvd.rs`, `intelrender.rs` | The Intel chip's own engines (Sandy and Ivy Bridge): one driver for the three (`Engine`: a ring of commands, jobs run and waited for) and one set of what the chip may be used for (`Can`: granted by start-up tests, taken back if an engine stops); the video engine's H.264 decoding commands; the render engine's rectangles and triangles |
| `cpuspeed.rs` | The processor's speed chosen by Solon (Intel HWP and ratios, AMD CPPC and P-states) |
| `laptop.rs`, `backlight.rs` | A laptop's lid, buttons, brightness and I2C touch devices from its firmware; the screen's backlight |
| `i2c.rs`, `i2chid.rs`, `bt.rs` | I2C controllers, touchpads and touch screens on them, and Bluetooth keyboards and mice |
| `optical.rs` | CD and DVD drives (ATAPI on SATA and IDE) |
| `xz.rs` | xz decompression (the Encyclopedia's ZIM files, the voices) |
| (Mail, the Camera, the Voice Recorder) | Run separately now, in `../apps/tools` with Experiments and Show me how (`guide.rs` here, built in there; the kernel keeps the things it points at and its icon): `mail.rs`, `mailui.rs` (reading `.eml` and `.mbox` email files — RFC 5322/MIME parsing, encoded-word headers, multipart, base64/quoted-printable, charsets, attachments — and the app that lists and shows them), `camera.rs` (photos into Photos > Camera), `recorder.rs` (FLAC into Music > Recordings), through Solon's calls for files, the camera and the microphone |
| `printers.rs`, `print.rs`, `printlang.rs` | The Printers app (its Print and Scan tabs, ink levels), page layout and printer languages |
| (the games) | Neon Grill Pinball, Starbase Breach, Solitaire, FreeCell, Mines and Sudoku run separately now: their source is in `../apps/games/src/games`, built into a program of its own with this folder's `g3d/`, `gfx.rs`, `font.rs` and `math/` |

## Documents

| File | What it is |
|---|---|
| (Writer, PDF, the Text Editor, Paint, Spreadsheets, Books, the Encyclopedia) | Run separately now: `../apps/docs` (`writer/`: Word files, their layout, equations, fields, the table of contents; `pdfui.rs`; `textedit.rs`; `paint.rs`; `documents.rs` and `sheetui.rs` with `chartdraw.rs`: Spreadsheets; `books.rs`, `epub.rs`, `reader.rs`: Books; `wiki.rs`, `zim.rs`: the Encyclopedia, offline Wikipedia from Kiwix's ZIM files), printing, opening and their files through Solon's calls |
| `docshell.rs`, `docapps.rs` | What the document apps share (the list of files, New, saving, "Save changes?", the print dialog, a file picker; built into `../apps/docs`), and which app opens which document, for Files and the search too |
| `pdf/` | Reading, drawing, editing and writing PDFs (the PDF app, Writer's "Save as PDF", scans kept as PDFs) |
| `doc/` | Spreadsheet and Word files' insides, shared with `../apps/docs`: .xlsx/.csv, formulas (`formula_more.rs`: the everyday functions; `fnhelp.rs`: what each takes), charts (`chart.rs`), filling series (`fill.rs`), ZIP and XML |
| `spell.rs` | Spelling for every app that edits text |
| `speak.rs`, `speech/` | Reading aloud: sentences played as they're made; the natural voice (`speech/vits.rs`: Piper's VITS voices run by Solon on every core, from the voice's ONNX file; `speech/ipa.rs`: words to IPA with the pronouncing dictionary) and the built-in one (`speech/text.rs`, `rules.rs`, `words.rs`: text to sounds; `synth.rs`: a formant synthesizer) |

## Photos, videos and sound files

| File | What it is |
|---|---|
| `image.rs`, `imgfmt/` | Decoding every photo format (JPEG, PNG, HEIC, WebP, GIF, TIFF, RAW previews, PSD...) |
| `video/` | H.264 encoding and decoding, AAC, FLAC, MP4 and AVI/WAV, for the Video Editor |
| `media/` | The players' engine: containers (MP4, MKV/WebM, AVI, MPEG, Ogg, FLAC, MP3, WAV, AIFF...), decoders (HEVC, VP8, VP9, MPEG-2/4, MP3, AAC, FLAC, Vorbis, Opus, AC-3, DTS...) and song tags; pictures decoded on a core of their own |
