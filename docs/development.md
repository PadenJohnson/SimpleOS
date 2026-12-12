# Developing Theos

Theos is a single Rust crate built for its own bare-metal target,
[`x86_64-theos.json`](../x86_64-theos.json), and started by its own boot loader
([`loader/`](../loader), below). Everything runs in the kernel: drivers, the desktop and the
apps.

The same crate also builds for 64-bit ARM (the Raspberry Pi 4) with Rust's own
`aarch64-unknown-none` target: `cargo build --release --target aarch64-unknown-none`. What's
different there is in `src/arch/aarch64/` (see [hardware.md](hardware.md#64-bit-arm-and-the-raspberry-pi-4-2026-12-01)).

The PC target is Rust's `x86_64-unknown-none` with the processor's floating-point and vector unit
(SSE2) in use instead of software floating point: decoding sound, pictures and fonts runs many
times faster. Every core switches the unit on first thing (`kmain` and `ap_entry`), and AVX2 as
well where the processor has it (`cpu::enable_simd`); interrupt handlers save the registers
they use. The standard library's `core` is built for it from source (`build-std` in
`.cargo/config.toml`, which is why `rust-toolchain.toml` asks for `rust-src`).

## The name (2026-12-11)

Theos was SimpleOS (the project, the boot screen and the README) and Solon (the kernel and
everything inside the code) until 11 December 2026, when both became Theos: the crate, the
targets (`x86_64-theos.json`, `apps/x86_64-theos-app.json`), the log's `theos:` lines, the
images (`dist/theos.img`, `theos-usb`), the sticks' labels (THEOSBOOT, THEOS), the log on
the stick (THEOSLOG.TXT), the backup folder ("Theos Backup"), the cache folders the tools use
(`~/.cache/theos-*`) and the repository (github.com/PadenJohnson/Theos; GitHub sends the old
address on to it). What was already out there goes on working, so a few things keep or
still accept the old name:

- Sticks labelled SOLONBOOT and SOLON are found and updated (`tools/update-stick.sh`; Theos
  itself finds its storage by the partition's type, not its label) and their labels left as
  they are; their SOLONLOG.TXT is kept with the new log.
- A drive with a "Solon Backup" folder and no "Theos Backup" is backed up to and restored
  from that folder.
- A resolution being tried, noted in the boot settings as `# solon-trial`, is still found.
- The library's GPT partition type still ends in the bytes "SOLONL", and the kernel's build
  tag is still `SOLON-KERNEL:` (computers set up before look for it in an update).
- The ACPI test tables (`tools/acpitest/tests/`) are compiled AML whose OEM ID is "SOLON",
  and the test writes the same into its own tables.

## What you need

- Rust: the nightly toolchain (with its source, for `build-std`) is picked automatically
  from `rust-toolchain.toml`. The first build compiles `core` too and takes a few minutes.
- QEMU with OVMF (UEFI firmware), and python3 for the test scripts.
  - Linux (including a Raspberry Pi): `qemu-system-x86`, `ovmf`, `python3`. On a Pi, QEMU
    emulates the PC in software, so booting takes about 25 seconds.
  - Windows: QEMU for Windows; the PowerShell scripts (`run.ps1`, `test.ps1`) find it.
  - For the ARM build (`./test.sh --arm`): `qemu-system-arm` and `qemu-efi-aarch64` (AAVMF).
    On a Raspberry Pi 4 or 5 running Linux, QEMU uses KVM and Theos boots in seconds.
- Nothing else: the boot loader is built with the rest (`loader/`, its own workspace; the
  first build compiles `core` for each of its four targets). Building a release image makes
  a key for signing kernels the first time (see [The boot loader](#the-boot-loader-2026-12-11)).

## Commands

| Command | What it does |
|---|---|
| `./run.sh` / `.\run.ps1` | Build and run in a QEMU window with the sample photos |
| `./test.sh` / `.\test.ps1` | Build and boot headless; drives the mouse and keyboard, takes screenshots, checks the log |
| `tools/make-usb.sh` / `.\tools\make-usb.ps1` | Build the real-PC USB files and disk image into `dist/` |
| `tools/make-usb.sh --pi` / `.\tools\make-usb.ps1 -Pi` | The same for a Raspberry Pi 4: `dist/theos-pi-usb/` and `dist/theos-pi.img` |
| `tools/get-pi-firmware.sh` | Download the Raspberry Pi 4's UEFI firmware once (`make-usb --pi` uses it) |
| `tools/publish-usb.sh` | Upload `dist/` to the GitHub release `latest` (run by the pre-push hook) |
| `tools/update-stick.sh` | Put the new Theos on a plugged-in Theos stick (run by the pre-push hook) |
| `tools/get-steamboat-willie.sh` | Download a public-domain test video and copy it onto a Theos stick |
| `tools/make-demo-music.sh` | Make the seven public-domain demo songs (one in each format Music plays) that `make-usb` puts on the stick; needs curl and FFmpeg |
| `.\tools\make-samples.ps1` | Regenerate the sample photos |

Host tools (each its own crate under `tools/`, built for the computer you work on, e.g.
`cargo build --release --target aarch64-unknown-linux-gnu` on a Pi):

| Tool | What it checks or makes |
|---|---|
| `tools/mkimg` | Builds FAT/exFAT/GPT test disks and the USB image, checks partition tables, decodes print jobs, copies files out of disk images (`exfat-get`), looks up crash addresses (`sym`), makes the stick's kernel without its symbol table (`strip`), signs kernels and puts the key into the boot loader (`sign-kernel`, `sign-loader`, `check-signature`), puts the boot loader's old-BIOS stages into an image (`bios-install`) |
| `tools/mediatest` | The players' decoders, frame by frame and sample by sample against FFmpeg (`audio`, `video`, `native`; `alac` compares Apple Lossless at full precision), song tags (`tags`), decoding speed (`speed`; on four threads as the kernel spreads a VP9 picture's tile columns over its cores, `MT_THREADS=1` for one) |
| `tools/videotest` | The H.264 encoder and decoder, AAC, FLAC, MP4 and AVI code against Windows' own codecs; `videotest accel <file.mp4>...` decodes through a stand-in for the graphics chip's video engine and compares |
| `tools/cdtest` | Audio CDs (a pretend disc, sample by sample, CD-Text); `cdtest udf <image> [folder]` reads a UDF disc image (from `genisoimage -udf`, `mkudffs`) and compares every file with the folder it was made from; `cdtest ntfs <image> [folder]` does the same for an NTFS volume (from `mkntfs -F`, filled through a loop mount); `cdtest drivecheck` runs Disks' "Check real size" (`src/drivecheck.rs`) on thirty pretend drives (genuine, fakes that lose or wrap round, with a write cache, worn, write-protected) and checks each verdict and that every drive is left as it was |
| `tools/pdftest`, `tools/doctest`, `tools/printtest` | PDF reading and writing, Word/Excel files (the spreadsheet engine: 367 checks, with the trend-line, matrix, loan and probability functions and Goal Seek against Excel's own examples, SciPy and numpy-financial; the functions added for everyday work against Excel's help; filling series; charts, sizes, borders and frozen panes kept in .xlsx files; the formula help covering exactly the functions the engine knows), printer languages |
| `tools/make-keymaps.py` | Makes `src/keymaps.rs` (the 40 keyboard layouts and what each accent makes with each letter) from xkeyboard-config's layouts with `xkbcomp` and X11's `keysymdef.h`. New layouts go at the end of its list: Settings keeps the chosen one by its place |
| `tools/edittest` | Keyboard layouts typed through (22 checks: a dozen layouts, AltGr, accents that wait, two layouts switched, Ctrl shortcuts by the Latin letter), ZIP archives (16 checks: made and unpacked again, old DOS names, locked and damaged members, names that climb out), and Writer and Spreadsheets themselves (235 checks): every control on screen, in every tab and with every menu and dialog open, at four window sizes (820x520 to 1920x1000), wholly inside the window, not on another, at least 24 pixels and with room for its words; then every tool used by clicking its own button (found by name) or pressing its keys, the result looked for in the document, Word and Excel files saved and read back, a PDF read by Theos's own PDF reader; pictures of each step go in the folder given. `edittest layout <folder>` draws one window at 1.5 and 2 times both ways (enlarged as the screen does it now, and drawn from its layout: `docs/drawing.md`'s pictures) |
| `tools/g3dtest` | The 3D graphics core against Vulkan's rasterization rules, pixel by pixel (triangles, lines, points), its ray tracing, materials, path tracer (lamps aimed at and the two ways to a light weighed, against sums worked out by hand) and picture developing against what can be worked out by hand, simplifying meshes, and the 3D Editor's mesh operations and files; with a file name, a picture and how long it takes; `traced out.ppm` path traces a scene and says how many rays a second |
| `tools/nvtest` | A laptop's second NVIDIA chip: its VBIOS scripts walked and run, and an HDMI monitor lit, against a pretend chip and display engine (needs the chip's VBIOS, which Theos saves on its stick); the EDID reader's timings and refresh rates (24 checks with `light`; `nvtest edid <file>` lists a saved EDID's timings) |
| `tools/heaptest` | The heap's allocator for big blocks (`src/tlsf.rs`): 1.5 million random allocations, frees and resizes checked block by block and the whole heap walked every 25,000 steps; then timed against the list allocator it replaced, on a heap in pieces |
| `tools/mathtest` | The mathematics core (`src/math`), 256 checks (`mathtest basin`: only the 5 on the pool's water; `mathtest solid`: only the 40 on solid bodies; `mathtest experiments`: only the experiments' 21; `mathtest shapes`: only the coordinate systems and the shapes by distance, 11; `mathtest shallow`: only the water as columns, 9: still water, a dam let go against Ritter's solution, a tank's sloshing, a tipped tank, water kept with spray flying, speed, still water over a bumpy floor, a solitary wave's run-up against Synolakis): the coordinate systems (vectors of both precisions as written by hand, 2D transforms there and back, a page's points to pixels, layout pixels to device pixels with edges meeting, the 3D camera and clip space); shapes at fractions of a pixel against 256 points a pixel, their areas wherever they lie, soft shadows against a true Gaussian blur, and how quick both are; the physics engine in the plane (a fall, a bounce, a pendulum, friction on a slope, a tower and a pyramid standing, an elastic collision, Newton's cradle, dominoes, 200 shapes poured; capsules, a flipper, a one-way gate, what's reported as hit) and in space (hulls built from points, masses against counting points, falls, slopes, a ball rolling without slipping at five sevenths of the slope's pull, a tumbling brick against Euler's equations, stacks, collisions, dominoes, 150 shapes poured); the laws both must keep (momentum and turning's momentum when nothing outside pushes, energy never gained, the same thing happening when a scene is moved, turned, listed backwards or measured in millimetres); typing slips forgiven; a chart's axis in round steps (10,000 random ranges covered, from zero as Excel does); roots and the distributions; AES against FIPS-197 (and the processor's instructions where the computer has them); a photo's lean; TeX's hyphenation and Knuth and Plass's line breaking; holidays in seventeen countries; sunrise, sunset and the moon against PyEphem; the random numbers' evenness (a die, numbers below n, shuffles); CRC-32, CRC-32C, CRC-16, FNV-1a, XXH64 and SHA-256 against their check values (and timed); look-alike photos' hashes (made smaller, re-saved, brighter, grainier, trimmed) and their groups; linear algebra (inverses, a singular matrix, random systems, a polynomial by least squares, Excel's own SLOPE and LINEST examples); smoothing (a finger's jitter and a quick stroke, the margin, a battery's swings, a copy's time left); pixels mixed side by side and four at a time exactly as one at a time; what changed between two pictures found tile by tile exactly as pixel by pixel (single pixels at tile and picture edges), its rectangles covering just those tiles, fingerprints that change with any one bit of any pixel (and 200,000 random tiles all different), every tile's fingerprint in one pass the same as one by one, and how quick each is on a 1080p screen; sRGB there and back, OKLab against Ottosson's figures, sRGB's white found to be D65 and every light's temperature and tint found again, the light in a picture, a picture's main colours, contrast and a colour brought into range; a Gaussian made of three boxes (its spread, its light kept, its shape; small blurs exact), bytes as floats, no dark fringe round a shape on nothing, a blurred edge's profile; resizing (the same size exactly, fine stripes averaged away, enlarging against the true picture), sampling between pixels, homographies, turning and back sharper than linear, a page's corners found and its true shape from a camera's photo, the largest quadrilateral; Béziers flattened within tolerance, strokes' ends and joins by their area, mitre limits, dashes, smooth lines through points; easing curves and a spring; sound's filters as their formulas, BS.1770's loudness check, the limiter and leveller, rate change, hiss taken out, slower and faster at the same pitch, higher and lower at the same pace, clicks mended and clean music left alone; neighbours found in cells, a rope, a cloth and jelly held together by their links (and a cloth torn), a solid jelly keeping its volume, friction on a slope as Coulomb's law says, water let go settling unsqueezed, leopard's spots and zebra's stripes growing (and spots on a ball, the ball's own Laplacian to 0.5%), the icosphere, Mandelbrot points told apart and four-at-once agreeing with one at a time, the Earth's year and a century of its energy (and tipped 30 degrees, its tilt kept), three bodies round the figure of eight; the FFT (of a line and of a grid) and cosine series against sums term by term, holes of any shape filled and Poisson's equation solved inside them, the 8x8 cosine transform and noise taken out (12 dB nearer clean, an edge kept sharp), holes filled from patches (a repeating pattern back exactly, a straight edge carried across), a spot covered and blended in, dust found and filled while a lamp post and a wire are kept, a faded print brought back, multigrid's speed on three sizes of grid, the fluid (nothing squeezed, no ink made, mirrored it flows the mirror image, a blob kept sharp), the pond's waves against water's dispersion formula and their energy; the quick sines and cosines, the scrambled Sobol numbers' evenness, spherical harmonics, the four-at-once numbers, spreading work over threads. `mathtest ink|inkdark|pondpic out.ppm [w h seconds [dish]]` and `mathtest scene <name> out.ppm` draw the Experiments' scenes in 3D; `mathtest fluid|pond [w h steps threads]` times the solvers |
| `tools/nettest` | The local network (`src/net`) against a pretend house: addresses, finding printers, TCP through a cable that loses frames, and that nothing can be sent or heard beyond the link. `house.py` is a real router and IPP printer-scanner in a virtual machine for Theos's emulator to plug into |
| `tools/wifitest` | The Wi-Fi station (`src/wifi`): the standards' test vectors for its cryptography, beacons and frames (19 checks); `wifitest house 9200` joins a real WPA2 router, hostapd on Linux's simulated radio in `house.py wifi`, and prints over it (26 checks). Start the house first with `QEMU_AARCH64=... python3 tools/nettest/house.py wifi 900`, stop it with `touch ~/.cache/theos-net/stop` |
| `tools/spell` | Builds the spelling dictionary from SCOWL's word lists |

## The mathematics core

`src/math` holds the numerical pieces more than one part of Theos uses, written and checked
once (`tools/mathtest`) and kept free of the kernel, so every host tool that checks a part
builds them too (a tool that includes `src/g3d` or `src/speech` also includes `src/math`
as `mod math` at its top): four numbers at once in the vector registers (`f4`: NEON on ARM,
SSE2 on a PC; the 3D core's grain filter and tree of boxes and the natural voice's
convolutions share it), the one function that spreads work over the cores (`par`: the
kernel gives it `smp::run` once), sines and cosines of a fraction of a turn (`trig`, 6.4
times quicker than libm's, within 2e-7), the scrambled Sobol numbers and a plain random
hash (`seq`), and spherical harmonics (`sh`). Before it, the 3D core and the voice each had
their own copy of the vector code and of the runner. What belongs to one part stays there:
the codecs' transforms (their numbers are checked against FFmpeg's to the last bit), the 3D
core's matrices with Vulkan's conventions. Moving the voice onto it changed nothing it
says: the same sentence comes out bit for bit the same.

For the Experiments app (2026-12-06) it gained four solvers:

- `poisson`: Poisson's equation between walls by multigrid (V-cycles of red-black
  Gauss-Seidel sweeps, what's left summed onto a grid of half the size, the answer added
  back smoothly). Measured: what's left is 30 times smaller after each cycle on 64 x 48,
  320 x 192 and 512 x 256 alike (34, 29 and 29).
- `fluid`: Stam's Stable Fluids on a staggered grid (flows kept on the cells' sides, so
  "as much in as out" is exact once the pressure is found: a random flow's squeezing goes
  from 37 to 0.000008 in eight cycles), the ink carried by looking back and then forward
  again (MacCormack: a blob carried a third of the way round a whirl keeps 78% of its
  height, 33% looking back only), kept within its neighbours' values (stirring for four
  seconds makes no ink and loses 2.3%). The three inks go together through `f4`. Putting
  small swirls back (vorticity confinement) is there but off: left running it feeds on its
  own grain and speckles the ink.
- `fft`: a complex FFT, and on it cosine series (waves between walls) by Makhoul's
  one-FFT method, one way and both.
- `wave`: a pond as a sum of standing waves, each swinging at water's own rate for its
  length, ω² = (g k + s k³) tanh(k d) (gravity, surface tension, depth), and stepped
  exactly whatever the step: one multiplication a wave and one transform back to heights.
  Against the formula a standing wave is right to 0.00002 of its height after 300 steps;
  without friction the energy after 8 seconds, off the walls and back, is what the pebble
  gave to a part in a thousand; rings are the same each way to 2 parts in ten million.

`src/sim` makes the two scenes of them, free of the kernel too (`ink.rs`: Beer and Lambert's
law for ink on paper; `pond.rs`: Snell's law to the floor, the caustics from the surface's
curvature, the sun's sparkle), so `mathtest ink|inkdark|pondpic out.ppm [w h seconds]` draws
them on the host. On a Raspberry Pi 4's four cores: the ink's 288 x 160 cells 5.9 ms a step
and 3.1 ms a picture at 1280 x 720; the pond's 512 x 256 waves 4.9 ms a step and 10 ms a
picture. `src/lab.rs` is the app and the two screensavers; `selftest=experiments` runs the
solvers and both pictures with the PC's own vector instructions.

For the Photos editor's Fix tab (2026-12-06) the core gained `poisson::Fill`, Poisson's
equation inside a region of any shape whose edge holds its values (red, green and blue at
once through `f4`), and `fft::Fft2`, the FFT of a grid. A coarse grid's cell is free only if
all four of its are; free when any was, the region grows at each size until nothing holds it
and the cycles run away (they did). Measured: holes of every shape (a disc, a ring, a hair a
cell wide, one against the grid's wall) filled to 0.005 of the field round them in 11
cycles; what's left 8 to 10 times smaller a cycle for holes 64, 256 and 1024 wide alike; a
256-wide hole 5.4 ms a cycle on the Pi (a 1024-wide one waits on memory: 133 ms).

`src/retouch.rs` (free of the kernel; `mathtest heal|dust in.ppm out.ppm` runs it on a real
photo):

- `find_source`: where a spot's cover comes from. The ring round the spot is compared with
  every place in a window round it at once (the sum of squared differences as three
  correlations: products of FFTs, on a copy at most 256 cells wide), places that would cover
  the spot with itself left out (another correlation), a little cost for distance; the best
  then looked at pixel by pixel. A blob on a repeating pattern: the cover lines up with the
  pattern (an offset of whole periods), found in 31 ms on a 480 x 320 picture.
- `heal`: the cover blended in by solving for the difference between picture and cover
  round the spot, spread smoothly over it (a membrane, which keeps the cover's own detail).
  A cover from where the light is 15% brighter meets its edge within 0.6 levels (pasted:
  10.4). Where the painting stopped short of the thing, the spot first grows over edge pixels
  far more unlike the cover than the edge's middle size (else the membrane smears them in).
  A tree on the horizon of a 1920-wide photo: found in 90 ms, covered in 33 ms.
- `dust`: opening and closing with a square (van Herk and Gil-Werman's three steps a value,
  whatever the square's size) give what stands out lighter or darker than its surroundings;
  it's dust if it stands out more than 6 times the photo's grain (from the Laplacian's middle
  size) and 5 times the average of what stands out round it (fainter stretches joined on, as
  edge finders do, so a faint hair is one hair), is no bigger than the square (or thin, and
  no longer than thirty), has no more than three other things found near it (texture comes
  in crowds), and what's round it is all alike (a bird's wing joins its body, a mast its
  boat). Filled with `Fill`. A made-up 1600 x 800 old print with 70 specks and 5 hairs: 73
  filled in 119 ms (two hairs lying over trees left: what's round them isn't alike). The
  five 1920-wide demo photos, which have no dust: 1, 10, 14, 16 and 108 filled (single
  specks of rock on snow, far-off birds, bits of leaves: dust to look at), every one said in
  the log with what was left alone and why.
- `faded_tables`: each colour stretched from its 0.4% to its 99.6% level, then bent so its
  middle comes a fifth of the way to the others'. (Five photos faded two ways, as dyes fade
  and evenly: a fifth was about as good as none or a quarter, three quarters worst every
  time, turning a warm photo cold.)

Then two more (2026-12-06, later), for noise reduction and big spots:

- `dct`: the 8 by 8 cosine transform (JPEG's) four numbers at a time, and on it Yu and
  Sapiro's denoising: every block two cells apart into cosines, those under a few times the
  noise's spread dropped, back, each cell the average of its sixteen blocks (sparser blocks
  counting for more). The spread is found from the finest diagonal detail's middle size
  (Donoho and Johnstone), on the plane and the plane halved. Measured: noise of spread 12 on
  a test picture found as 11.8, the picture 26.6 dB from clean before and 42.3 dB after, an
  edge of 70 levels still 60 or more across four cells; a 1024 x 1024 plane 73 ms on the
  Pi's four cores. `retouch::denoise` does brightness and two colour differences in bands
  of rows (little memory for a big photo), skipping a plane with nothing to take out (a
  JPEG's colour); a 1920 x 1280 photo 1.0 s on the Pi, the editor's 1024 x 682 copy 0.3 s.
- `patch`: filling a hole from patches (Wexler, Shechtman and Irani 2007; the matches by
  PatchMatch, Barnes and others 2009), on halved copies first, in sixteen bands of rows
  that read only their own matches (the same answer every time, on any number of cores);
  votes weighed by how much closer than the closest patch over the cell; the edge blended
  as `heal` does, with the patches as the cover. Measured: a hole 52 wide in a repeating
  pattern filled exactly (0.0 levels off, 25.2 filled smoothly); a straight edge through a
  hole carried across with none of 2109 cells on the wrong side; a hole 120 by 80 in 600
  by 400 in 99 ms. Tried and dropped, on real photos: starting the smallest copy from a
  smooth fill and comparing all of each patch (smooth patches matched smooth places: blurs);
  even votes (blurs); votes weighed against the usual match (a cell with no close patch was
  never made anything); searching three times the hole's size round it (a sea matched the
  sky above it); rebuilding the hole from its matches' Laplacians, screened or not (the
  thing's leftovers round the hole spread into coloured glows, or blocks stayed).
- Which covers a spot: one place, unless the spot is big (2,500 pixels on the editor's
  copy) and the best one place fits poorly (rated over 1.0: the difference round the spot
  per cell over how much its surroundings vary). A tree on a sunset horizon rated 0.21 and
  came out better from one place; leaves (1.8), snow (2.2) and waves (6.0) better from
  patches.
- Zoom: the editor's view samples the photo (the small copy, or a copy decoded again at up
  to 3072 pixels when zoomed past it) through the turn, straightening and crop, a
  straight-line mapping worked out from three corners; faded colours use the whole photo's
  counts and clarity reaches as far as on the whole, so a part looks as the whole will.

`selftest=retouch` runs a spot on a pattern, a cover from brighter light, twenty specks of
dust, a big spot built up from patches and noise taken out, with the processor's own vector
instructions.

For six more experiments (2026-12-06, later still) the core gained:

- `grid`: a point's neighbours found by sorting the points into cells as wide as the reach
  (a counting sort); checked against looking at every point.
- `pbd`: particles and links (and triangles keeping their area), stepped by XPBD in many
  small steps with one nudge each (Macklin and others, "Small Steps", 2019); links can
  tear. Measured: a rope of 40 rigid links swung down for 3 s stays within 0.63% of its
  length (40 steps a frame); a cloth 24 by 18 hung by two corners 1.5 ms a frame, and torn
  when a corner is pulled hard; jelly dropped on a floor keeps its area to 0.1%.
- `pbf`: position-based fluids (Macklin and Müller, 2013) in two dimensions: each drop's
  density held at rest (only pushed apart, never pulled: a free surface), a small push for
  drops very close, a little of the neighbours' speed shared (XSPH). Drops on top of each
  other (pushed into a wall together) are given a direction to part in. Measured: 4,680
  drops let go as a dam settle in 15 s squeezed 9% at most, every drop in the box; 18 ms a
  frame on the Pi's cores. Two steps a frame let falling drops pass through each other and
  pile up squeezed three times over; four don't.
- `shallow` (2026-12-11): water as its surface, the shallow-water equations along a channel
  (columns of depth and flow) by Kurganov and Petrova's central-upwind scheme: second order,
  depths never below zero, nothing special where the floor is dry; as many short steps as
  the fastest wave needs (under half a column a step). `Spray`: loose drops thrown where the
  water runs up a wall, breaks down a steep front or jumps (fast shallow water into deep),
  taken from the columns round them and given back, with their push, where they land (over
  five columns: one column's worth made notches and spikes). Measured (`mathtest shallow`):
  still water stays still; a 1 m dam let go onto a dry floor after 1 s is 0.446 m deep
  where it stood (Ritter: 0.444), the flow there 0.928 m²/s (0.928), the profile within
  0.12% of the depth on average, a centimetre deep 5.24 m out (5.32); a 4 m tank half a
  metre deep sloshes every 3.612 s (2L/√(gh) = 3.612), 61% of the wave left after 12 s;
  tipped 0.2 rad the water settles sloping 0.2027 (the tangent: 0.2027); water in the
  columns and in flight together the same to a part in a million; a frame's worth of the
  Experiments' tank (160 columns, 11 short steps) 0.36 ms on one core of the Pi, where the
  drops take 14 ms a step on four. (The Experiments' two glass-tank scenes built on these,
  "Pouring water" with the drops and "Waves in a tank" with the columns, were replaced by
  "A pool" on 2026-12-11: see below. The beach still uses the columns.)
  A floor that isn't flat (for the beach): Audusse and others' hydrostatic reconstruction
  (2004) at second order, each column's surface and floor slope reconstructed, the depths
  either side of a face taken over the higher of the two floors, and the floor's push
  inside the column added at its middle. Still water stays still over any floor; depths a
  column can't reach on a slope (the reconstruction would make one side below zero) are
  set to keep its water, or flat where the surface is level with a wet neighbour, so the
  water's edge doesn't creep. (First order left films a few centimetres thick standing on
  the sand: the beach flooded.) An open sea at the left: waves come in and go out through
  it, the depth and flow at the edge from the characteristics (the incoming one from the
  sea's wave, the outgoing one from the water inside). Measured: water at rest over a
  bumpy floor with a hump standing out of it moves less than 1e-5 m/s; a solitary wave
  (height 0.0185 of the depth) runs up a 1 in 19.85 beach to 0.0875 of the depth,
  where Synolakis's experiments and formula (1987) give 0.0861.
- `rd`: Gray and Scott's reaction and diffusion with Karl Sims's nine-point Laplacian, four
  cells at a time: 8,000 steps of a 160 x 160 coat in 0.61 s; leopard's numbers make 79
  separate spots, zebra's 13 long bands.
- `fractal`: the Mandelbrot set's smooth count, four points at once in single precision
  while the points are 2e-6 apart or more, double precision deeper; the main heart and the
  left bulb known by formula. Single and double agree within 0.02 where points run off
  soon. 640 x 400 of the whole set in 8 ms; at a billion times closer in Seahorse Valley
  (2,323 steps a point) 0.5 s.
- `orbit`: Newton's gravity in double precision by leapfrog. The Earth comes back within
  5e-5 AU after a year and keeps its energy to 4e-13 over a century; three bodies on
  Moore's figure of eight come back within 2e-5 after a period.

`src/sim/{liquid,cloth,patterns,mandel,planets,sand}.rs` are the scenes, behind
`sim::Scene` (stepped, drawn, pointer, buttons, a hint and figures), drawn with
`sim/paint.rs`; `mathtest scene <name> out.ppm` draws any of them on the host.

For sound (2026-12-06, last of the day) the core gained:

- `audio`: the cookbook's biquads (low and high pass, peak, shelves; the formula's gain and a
  tone's measured gain agree to 0.01 dB); BS.1770-4 loudness with its K weighting at 48 kHz
  (its own check, a full-scale 997 Hz tone in one channel, reads -3.01 LUFS; silence gated
  out); a leveller on short-term loudness (quick down, slow up, held in silence: passages 13
  LU apart both within 1.3 LU of its -18 aim); a limiter (instant down, 0.1 s back; a tune
  turned up four times never over); the windowed-sinc rate change, now also the video and
  music engine's (a 1 kHz tone from 44.1 to 48 kHz 75.7 dB clean).
- `spectral`: short-time spectra and bands for the moving bars; noise reduction with the noise
  learnt from the quietest tenth, Wiener's gain from Ephraim and Malah's decision-directed
  signal-to-noise ratio, square-root Hann windows halfway overlapping, worked through
  streaming (little memory for a long song). Hiss on a melody: 11.2 dB clean before, 19.4
  after; 20 s of stereo in 0.36 s on the Pi. (A test of three tones held 20 s is what hum
  looks like: it took them out too.)
- `stretch`: WSOLA with 32 ms pieces, each moved by up to 10 ms to the best correlation
  (coarse then fine); 440 Hz stays 439.5 Hz at 0.75 and 1.5 times; three minutes a quarter
  faster in 1 s on the Pi (it was quadratic until input stopped being shifted along every
  piece); with the resampler, an octave up gives 880.4 Hz.
- `restore`: Burg's method fits each 4,096 samples, misses beyond eight (to four) times the
  local usual miss and at least -54 dB are clicks, mended by least-squares autoregressive
  interpolation (Cholesky). 60 clicks on a melody mended, 20 times nearer clean; a clean
  melody left exactly as it was. (Judged against the whole block's usual miss, notes' starts
  counted as clicks; without the floor, a very clean recording's gentlest onsets did.)

`src/soundfx.rs` is the stage everything plays through (`hda::queue`): bass and treble shelves,
clearer voices (+6 dB at 2.8 kHz, -4 dB below 200 Hz), the leveller, the limiter; untouched
when all is normal. `selftest=sound` checks it and the mathematics with the processor's own
vector instructions.

For graphics (2026-12-06, later still) the core gained, and Theos uses:

- `colour`: sRGB and linear light (the photo editor's tables and the 3D core's conversions
  now come from here), OKLab (Ottosson's figures for red to five places), the Planckian locus
  (Kim et al.) with tint as Duv: sRGB's white comes out 6501 K, Duv +0.0032 (D65: 6504 K,
  +0.0032), and a light's temperature is found again within 0.05%. White balance is von
  Kries gains between two lights; the "shades of grey" estimate found a room lit by 3200 K at
  3198 K. A picture's main colours by k-means in OKLab, WCAG contrast, chroma brought into
  range keeping lightness and hue. Used by: the editor's Temperature (mireds, cooler the exact
  inverse of warmer), Auto white balance (in QEMU, a page under a 3800 K lamp read as 3817 K
  and came out white), Night light (`screen.rs` scales each channel on the way to the screen;
  white is (255, 200, 132) at 3400 K) and the highlight colour picked from the background
  (`gfx::accent`, which the desktop and the apps that used their own copy of Theos's blue now
  share).
- `blur`: a Gaussian of any size for the same cost per pixel (three box blurs, Kovesi's
  widths: within 6.4% of a true Gaussian's shape along a line; under 3 pixels the Gaussian's
  own weights, within 0.03%), on 16-bit planes, pixels (opacity weighed in: no dark fringe)
  and floats, rows and then strips of columns on every core: a 1920x1080 picture at 20 pixels
  in 84 ms and a 24-megapixel plane in 435 ms on the Pi's four cores (210 ms for the first in
  the ARM kernel under QEMU). And a blurred edge's profile (½ erfc), which `Canvas::shadow`
  now draws. Used by: the editor's clarity and sharpening (the same strength as before),
  Glow (what's lighter than the middle, blurred and screened over), Background blur (from
  nothing a sixth of the picture from the focus to all of it at five twelfths) and the glass.
- `resize`: linear, Catmull-Rom and Lanczos filters widened when shrinking (fine stripes
  shrunk 4 times: 8 levels of 120 left, against every fourth pixel's 120), cubic sampling
  (a photo turned 3 degrees and back: 50.8 dB, against 39.9 sampling linearly; straightening
  now uses it), warping through any map, homographies, finding a page (Otsu, labelled
  pieces, convex hull, the quadrilateral of most area) and its true shape (Zhang and He's
  camera from four corners: exact on pages photographed at an angle, where the sides'
  lengths alone were 72% off). Enlarging twice: cubic 51.2 dB, Lanczos 50.9, linear 38.3, so
  print enlargements use the cubic and shrinking uses Lanczos (12 megapixels to 1600x1200 in
  335 ms). Used by: the editor's "Straighten a page" (in QEMU: found in a 480-pixel copy,
  flattened to 933x1200 for a page 850 by 1100, within 0.6%; saved full size in 650 ms).
- `curve`: Béziers flattened by Wang's formula (a quarter circle of radius 100 within 0.25 in
  12 pieces), strokes as pieces all one way round for the nonzero rule (mitred, round and
  bevelled joins, cut, round and square ends, the mitre limit: areas within 0.4% of the
  exact ones), dashes, centripetal Catmull-Rom through points. Used by: PDF strokes (now with
  the file's joins and mitre limit, `j`, `M` and the graphics state's LC/LJ/ML), Paint's line
  and brush (each stroke a coverage mask, so pieces overlapping don't darken).
- `motion`: CSS's cubic-bezier easing (its "ease" is 0.8024 halfway, as in browsers) and a
  critically damped spring stepped exactly. Used by: the desktop's fades, Photo Frame's
  cross-fades and the wheel's glide (the app scrolls as before; the desktop puts its list
  back and springs it there through `scroll_info`/`set_scroll`, so every app with a scroll
  bar glides; caught in QEMU at 180 of 240 pixels on the way).

`selftest=graphics` checks these with the processor's own vector instructions and cores,
and where they're used: a hand-made PDF's mitred, round and bevelled joins by the pixels at
a Λ's apex, a page found and flattened by the editor, glow beside a light and nothing far
off, background blur at the corners and not at the focus, auto white balance on 4000 K
(-60), a highlight from an orange picture.

Then six more (2026-12-07), each replacing copies or giving the system something new:

- `sun`: sunrise, sunset, solar noon and civil twilight (NOAA's solar calculator, refined at
  the event's own time) and the moon's phase and the next new and full moon (Meeus's main
  terms). Against PyEphem over a year at eight towns from 64°N to 34°S: sunrise and sunset
  within 0.11 minutes, the moon's lit part within 0.2%, new and full moons within 0.4 hours.
  `src/places.rs` has about 120 towns with their time zones and summer-time rules. Used by:
  Settings > Date & time's "Where you are", Night light at sunset, the Clock's and the
  Calendar's sun and moon (in QEMU: London on 7 December 2026, sunrise 7:52 AM and sunset
  3:52 PM, the almanac's 7:53 and 3:52; the new moon on the 9th and the full moon on the
  24th marked).
- `rand`: one random-number generator for Theos's own randomness (SplitMix64; the system's
  stream one atomic add, so every core draws at once), numbers below n unbiased (Lemire's
  multiply instead of a remainder) and fair shuffles. It replaced five: the games', Music's
  and the slideshow's shuffles, the spreadsheet's RAND and RANDBETWEEN, the Encyclopedia's
  "Surprise me", the sand experiment's. A die thrown 600,000 times: chi-squared 2.7 (the
  0.1% bound is 20.5); every order of four things in 240,000 shuffles: 19.1 (bound 49.7).
- `check`: one of each checksum and hash: CRC-32 and CRC-32C eight bytes at a time
  (slicing-by-8, 822 MB/s on the Pi 4, 16.8 times a bit at a time), CRC-16, FNV-1a, XXH64
  (2,313 MB/s, 7.7 times FNV-1a) and SHA-256 (81 MB/s), against their published check
  values and the xxhash library. It replaced four copies of CRC-32 (GPT, Wi-Fi firmware,
  BitLocker, PNG), two of SHA-256 (BitLocker, PDF passwords), ext4's CRC-32C and CRC-16 and
  Backup's FNV-1a; cryptsetup's BitLocker volumes and 300 files written to ext2, ext3 and
  ext4 (checked by `e2fsck -fn`) as before.
- `similar`: photos that look alike: a perceptual hash (the low frequencies of a 32 by 32
  grey copy's cosine transform against their median; within 4 bits for a photo halved,
  saved as a rough JPEG, 10% brighter, grainier or trimmed 2%, at least 20 apart between
  different photos) and groups by union-find, exact copies first by their bytes' XXH64
  (every pair of 10,000 photos in 174 ms). Used by: Photos' Duplicates (in QEMU: of nine
  photos, the copy in another folder, a half-size re-save, a brightened copy and a PNG copy
  each grouped with their original, the one photo with no copy left out; delete and Undo).
- `linalg`: LU with the largest pivot (solve, inverse, determinant), Cholesky, least
  squares by Householder's QR (a degree-5 polynomial found again from 60 points to 2e-14,
  the normal equations 2e-11) and fits with LINEST's statistics (Excel's office-building
  example to every figure). It replaced the homography's own elimination and the record
  restorer's Cholesky. Used by: the spreadsheet's SLOPE, INTERCEPT, RSQ, CORREL, FORECAST,
  STEYX, LINEST, TREND, MMULT, MINVERSE, MDETERM and TRANSPOSE (`tools/doctest`).
- `smooth`: the 1€ filter (a still finger's jitter: 43 pixels of wandering in 2 s instead
  of 372; a quick stroke 5 pixels behind where a plain filter is 159), a margin a resting
  finger can wobble in, time-weighted averages and a smoothed rate with "time left". Used
  by: touchpads (a resting finger's wobble moves the pointer 0 pixels in 2 s, a long swipe
  1,092 of 1,100) and touch screens' drags (a third as wobbly), the battery's time left (a
  battery drawing 8 W and 24 W in turn: 2.2 to 2.9 hours, where the moment's rate says 1.7
  to 5.0), Backup's "about 4 min left" (within 6% for big and small files mixed).
- `scale` (2026-12-08): round numbers for a chart's axis (Heckbert's nice numbers: steps of
  1, 2 or 5 times a power of ten, about as many as fit), from zero when the numbers allow it
  (Excel's rule: all on one side, the smallest under 5/6 of the largest), the decimals the
  labels need, and every how many labels fit along an axis. Used by Spreadsheets' charts.

And six more the same day, later:

- `fuzzy`: what was meant despite a typing slip: the edit distance with swaps
  (Damerau-Levenshtein, optimal string alignment) against a word or its start, one slip
  allowed in four to seven letters, two in more (with the first letter right), none in
  three, and "ph" heard as "f". 5,000 names looked through in 19 ms. Used by: the
  Applications menu (in QEMU: "calender" finds the Calendar), Contacts', Notes', Music's and
  Photos' search boxes.
- `solve` and `stats`: Brent's method (the square root of 2 in 10 tries) and stepping out
  from a guess until the answer is passed; the normal distribution and its inverse (Acklam's
  approximation and one Halley step: back where it started within 9e-15 from a billionth to
  1), Student's t, chi-squared, binomial and Poisson from the incomplete beta and gamma
  functions. Used by: the spreadsheet's NPV to QUARTILE (44 functions, against Excel's
  examples, SciPy and numpy-financial in `tools/doctest`) and Goal Seek (`src/doc/goal.rs`;
  in QEMU: a loan's payment aimed at 200, the rate 9.24%).
- `aes`: AES once (four copies before: Bluetooth, BitLocker, Wi-Fi, PDF), by tables (111
  MB/s on the Pi 4) or by AES-NI or ARMv8's AES instructions, four blocks at once, used
  only after they give FIPS-197's answers at start (in QEMU: both, on emulated processors
  that have them; the Pi 4 has none). BitLocker's sectors now go through it many blocks at a
  time; cryptsetup's volumes, Wi-Fi's 19 checks and Bluetooth's pairing examples as before.
- `hough`: a photo's lean from its strongest lines near level or upright (the Hough
  transform, then a least-squares line through each one's own edges; the middle of the
  longest lines' leans). Made-up horizons and walls within 0.01 degrees; real photos turned
  by known angles within 0.23. Used by: the editor's "Level horizon" (in QEMU: a photo
  turned 4 degrees levelled by 3.8).
- `hyphen` and `linebreak`: Liang's hyphenation with TeX's American English patterns
  (`assets/hyph/`), and Knuth and Plass's line breaking (on their own paragraph in lines of
  40: the loosest line 0.75 of its stretch, against 3.20 filling each line in turn). Used
  by: Books (justified and hyphenated) and Writer's justified paragraphs.

And `src/holidays.rs` (kernel-free, checked by `tools/mathtest`): seventeen countries'
holidays from their rules, Orthodox Easter included; the Calendar shows the chosen town's.

Then a physics engine (2026-12-07, last):

- `rigid`: rigid bodies in a plane, circles and convex polygons (any outline, its convex
  hull taken), by position-based dynamics as `pbd` moves cloth (Müller, Macklin, Chentanez,
  Jeschke and Kim 2020): 24 small steps a step, in each the bodies moved, then two passes of
  contacts and joints pushing them apart or together, their velocities taken from how far
  they moved, then bounce and sliding friction as impulses. Contacts are found once a step
  (sweep and prune along x, the separating axis test, a face clipped against the other for
  up to two points, a little ahead so quick things don't pass through), and a pair touching
  at two points is pushed at both at once (a 2 by 2 solve, Box2D's block solver for
  positions), so a box lands square. Friction as Coulomb: held while the push along stays
  under grip times the push into it, otherwise an impulse against the slip, at most slide
  times the normal impulse (the positions' and the bounce's: counting only the first made it
  a twentieth off). Groups of bodies that touch or are joined wake together and sleep
  together. Double precision: a resting box sinks about 3 micrometres a small step before it's
  pushed back, below what single precision can tell a few metres from the origin (friction
  was a tenth off; in double, within half a percent). Pins, rods and ropes, each with its
  softness, and a hand that drags a body. Measured (`tools/mathtest`): a 1 s fall 4.908 m
  (4.905), a bounce of 0.8 back to 1.28 m of 2 (1.28), a pendulum's period 2.838 s (2.837)
  with 99% of its swing after 30 s, a box sliding down 20 degrees with friction 0.2 1.52 m in
  a second (1.51 by the formula) and held by 0.5, a tower of 10 within 0.2 mm and a pyramid
  of 55 within 6 mm after 10 s (both asleep), an elastic collision's velocities exactly and
  momentum to 0.00%, Newton's cradle's last ball up 0.60 m of the first's 0.60, 20
  dominoes down, 200 shapes poured into a box in 6.5 ms a step. Used by: the Experiments'
  "Blocks and balls" (`sim/blocks.rs`).

Then solid things in space, and more for the plane (2026-12-08, last):

- `rigid` grew what a game needs: a line with a rounded thickness (walls, posts, capsules)
  and polygons with rounded corners; bodies the program moves (`kinematic`: a flipper, a
  lift) that push without being pushed; gates that stop things one way only; sensors;
  bodies switched off for a while; a list after each step of what met what, how fast and
  how hard (`hits`); resistance to rolling; a length unit other than the metre; and where a
  circle is one of a pair, its touching point found afresh every small step (a ball along a
  wall made of pieces follows the shape, not the plane it first met). Measured: three logs
  stacked rest at 0.250, 0.750 and 1.250 m; a ball at 30 m/s inside a ring of 48 walls for
  3 s never gets past them; a flipper turning at 5 rad/s sends a resting ball off at 4.90
  m/s (1.5 x 3.27, as two such bodies should) without slowing; a ball with 1 cm of rolling
  resistance stops after 7.65 m (7.65 by the formula). Neon Grill Pinball runs on it now
  (walls, posts, targets and slingshots as lines, bumpers as discs, flippers as capsules
  the game turns, the rules reading `hits`); a robot player's games came out the same
  length as on the game's old hand-written physics, with no ball stuck or outside the
  table in 40 games, at 51 microseconds a 10 ms tick.
- `rigid3`: the same in three dimensions. Balls, and convex solids as their corners, flat
  faces and edges (`Hull`): `Hull::build` finds them for any points (every plane through
  three with the rest on one side is a face; points on one plane make one face; a result
  that doesn't close up, by Euler's formula, is refused), and `Body::solid` makes a body of
  whatever points it's given: a ball if they lie on one, a slab if they're flat, the hull
  otherwise, through the points furthest out in 134 directions if there are more than 96
  (a ring of 576 points: a hull of 130 corners in 35 ms). Mass, centre of mass and moments
  of inertia exactly, as a sum over tetrahedra (a lopsided hull: within 0.45% of counting
  400,000 points). Where things touch is found by the separating axis test (Gregorius
  2013): faces against the other's furthest corner, and the pairs of edges whose arcs
  cross on the sphere of directions; a face clipped against the other's sides and four
  points kept; a ball against anything found afresh every small step.
- `contact` and `laws`: the engine in space was first written as the one in the plane is
  (positions nudged apart, velocities taken from them) and needed four separate cures
  before it behaved: friction moved onto velocities (towers trembled), a special case for
  faces at rest (a box on a slope crept 3 mm a second), the pairs gone through in a fixed
  order (a pyramid drifted 6 mm in ten seconds), and a limit on how fast overlaps were
  undone (150 boxes poured from 17 m burst apart). The second version states touching
  as the one problem it is, and none of the four is needed:
  - `contact`: at every touching point, three pushes (into each other, two along the
    surface), each found as what ends that point's own closing or slipping, within what
    it may be: a push into each other never pulls, friction stays within Coulomb's cone
    and at its limit points straight against the slip. That is going downhill, one push
    at a time, on the one function whose lowest point is the motion nearest free motion
    that the contacts allow (Gauss's principle of least constraint), and each small step
    starts from the last one's answer. A held box is then the answer itself, a tower at
    rest starts from an answer already right, and overlaps are undone by a well-damped
    spring worked out exactly for the step (Catto's soft constraints), whose speed a
    second pass takes off again. Along the surface one number serves both directions (the
    2 by 2's larger own value): solved as a 2 by 2, friction at its limit pointed aside
    and sliding boxes were held back a tenth too little.
  - `laws`: momentum, the momentum of turning, and energy, added up for anything that
    moves (`Tally`), followed over a run (`Watch`), with a brake for energy the laws
    don't allow (`ease`). Asked of the engine as tests, they found three faults at once
    that the measured scenes had not: a pair's two bodies were pushed each at its own
    point, so the momentum of their turning drifted by a hundredth in six seconds (now at
    one place half way between, and kept to 14 figures, as Newton's third law says; the
    plane's engine had the same fault and is 800 times nearer for the same cure, and its
    pyramid of 55 creeps half as far); the bounce was worked out at the end of the step
    with the pair as it had turned meanwhile, and perfect bounces gained a thousandth of
    their energy (now in the small step they meet in); and the first brake counted a body
    lifted out of an overlap against what the others had gained by falling. The other
    half of the laws is sameness: the same scene moved 85 m, turned a radian, listed
    backwards or measured in millimetres ends where it did (to 0.06 mm, 0.06 mm, 8 mm
    and 14 figures after 2 s). Both engines now keep the brake as a guard (a group whose
    motion has more energy than it began the step with and gained by falling gives the
    extra back out of the motion within it, its momentum and its turning's untouched):
    it doesn't act while all is well (150 shapes poured, a pinball robot's 40 games: not
    once), and nothing can fly apart on screen whatever is wrong one day.
  Measured (`tools/mathtest`), first version then second where they differ: a 1 s fall
  4.908 then 4.915 m (4.905: 8 small steps a step instead of 24); a bounce of 0.8 from 2 m
  back to 1.28 then 1.27 m (1.28); a box held on a 20 degree slope creeping 0.12 mm then
  0.00 mm in ten seconds; sliding down it with friction 0.2, 0.758 then 0.759 m in a
  second (0.755); a ball rolling down it 1.199 then 1.201 m (1.198); a box sliding at 3 m/s
  with friction 0.4 stopped after 1.148 then 1.146 m (1.147); a 1 x 2 x 3 brick spun about
  its middle axis flipping over 3 times in 20 s, first after 2.73 s (Euler's equations by
  Runge-Kutta: the same), its turning momentum kept to 11 figures; a box dropped askew
  from 3 m flat and asleep after 1.7 then 1.5 s; a tower of 8 boxes with its top 0.16 then
  1.1 mm low (the spring that undoes overlaps gives a little under load) and leaning 0.05
  then 0.4 mm, a pyramid of 30 within 0.04 then 0.11 mm, all still; a box into a box with
  no bounce both going on at 1.000 m/s; a pendulum's period 2.838 s (2.837); a 32-sided
  cylinder staying on a 4 degree slope (2.0 then 0.1 mm in 3 s) and rolling down a 15
  degree one; 12 dominoes down; 150 boxes, balls, prisms and pyramids poured into a tray
  from up to 17 m, none out, all asleep after 7 then 6 s, at about 19 then 9 ms a step
  while they're all moving (a pyramid of 30: 5 then 3 ms), nothing once asleep. Used by:
  the 3D Editor's Drop, Mines (the tiles a mine throws up), the card games (the cards
  when a game is won) and Starbase Breach (a robot's pieces).

## The games in 3D

All six games are drawn by the 3D graphics core (`g3d`). The pinball table, the card games,
Mines and Sudoku share a stage, `src/g3d/stage.rs` (it was in the games' own folder until the Experiments needed it too; the games themselves are now `apps/games`, a program of their own): a camera over a table (`look_down` moves it
back until a given box just fits), one lamp, and meshes (`block`, `plate`, `drum`, `prism`,
`bar`, `card`). What the first versions taught, measured on one core of a Raspberry Pi 4
at 840x600 (the kernel spreads a draw over all four):

- A Mines board drawn the obvious way took 225 ms a picture. Three quarters of that was
  work per pixel that didn't need doing there: the light is now worked out at each corner
  (`Matt`, one interpolated vector instead of three: for a flat face it's the same at every
  pixel anyway), and only chrome keeps the per-pixel stage (`Surface`); pictures are sampled
  by a bilinear filter in whole numbers from the full-size picture (the core's own sampler,
  with its smaller copies and slanted surfaces, cost three times as much and the games'
  pictures are seen nearly face on at about their own size); things are drawn front to
  back, shadows last, so what's hidden is rejected by depth before it's coloured; and the
  table itself is the backdrop, not a plane across the whole picture. 45 to 55 ms.
- Every draw call is spread over the cores, which costs something each time: a board's 480
  tiles are gathered into one mesh (`Batch`) and drawn at once; their faces (numbers,
  cards) are parts of one sheet of pictures drawn with the 2D canvas.
- A shadow is the thing flattened onto the table along the light and drawn dark and
  see-through with depth written and "nearer only" compared, so overlapping shadows darken
  a pixel once. Each thing's shadow is that of a plain plate, not of all its faces (a
  quarter of Sudoku's time went on shadows before). And no depth nudge: at the camera's
  distance the smallest one lifted shadows over the lowest cards.
- While nothing moves the picture is drawn four times a fraction of a pixel apart and
  averaged (`g3d::post::Gather`), so a board at rest has smooth edges; a game says what its
  picture depends on with one number (`begin(w, h, key)`).
- The pinball never rests, so what never moves on it (cabinet, playfield, rails, bumpers) is
  drawn once (four times over, smoothed) and kept with its depths; a frame starts from a
  copy of that and adds the lit lamps (their pictures laid over the playfield, one draw),
  targets, flippers, spinner, plunger, balls and the see-through ramp: 11 to 14 ms a
  picture on one core at 690x720, against 7.5 ms for the flat table it replaces.
- The pointer: a pixel's line of sight is taken to the table (`on_table`), so a click finds
  its tile or card through the camera. The card games keep their flat layout in window
  pixels and show it a card's width to the unit.

Neon Grill is now physical in three dimensions too (2026-12-08): `pinball/machine.rs`
builds the table in `math::rigid3`, in millimetres, on a playfield leaning 8 degrees
(gravity 1,400 mm/s² along it and 9,710 into it) under glass. Every wall, post, guide and
slingshot is a solid bar with round ends (`bar_points`, the same shape `table3d.rs` draws
face by face from the body); the bumpers are 20-sided drums; the flippers tapered bars the
game turns about their pivots (kinematic: their middle's speed is the turning about the
pivot, and each step they're put exactly where the game's angle says); the ramp is slabs
and side walls 3 mm thick following its path, rising to a hairpin 66 mm up (level at both
ends of the climb, so the ball meets no step), walled down to the playfield where it's low
and closed across where it becomes ball-high, so nothing gets under it; the spinner and
the gate are plates hung on two pins (the gate with a stop behind it on the lane's side, so
it swings only out of the lane); the drop targets and the plunger are blocks the game
moves. The rules read the step's hits as before; the ramp, the spinner, the gate and the
plunger are no longer scripted. What the robot player (`gamebench pinsim`, outside the
tree) and single shots found on the way:

- The flat table's walls had no thickness. Solid rails 3 to 5 mm thick left the inlanes'
  slanted channel narrower than a ball, and the robot's balls wedged there: the inlane
  guides and the slingshots' bottom corners moved 5 and 6 mm apart.
- The gate's flap first overlapped the walls at its ends and jammed open; it stops 9 mm
  short of each now.
- A rolling ball was being held back by the engine itself: on a plain slope it levelled off
  under 700 mm/s, where it should keep speeding up at five sevenths of the slope's pull. A
  ball's touching point was found afresh at the start of each small step, but the solver's
  second pass, after things had moved, pushed at that point as it had turned with the ball,
  up and forward of where it touched, against its turning. It's found afresh for both
  passes now (`World::prepare`), and a ball on an 8-degree slope reaches 2,000.0 mm/s after
  2 s, as five sevenths of the pull gives, slipping 0.07 mm/s (`mathtest`, 40 solid-body
  checks).
- With rolling right, the plunger's strike was too hard: a ball struck from rest skids,
  keeping five sevenths of its speed, then slows at five sevenths of the pull. Struck at
  1,600 mm/s it just gets through the gate, at about 2,000 it tops the arch slowly enough to
  fall into the E-A-T lanes, harder it goes round the orbit (strike 1,600 + 850 × pull).
  The plunger's face doesn't bounce the ball: it leaves at the plunger's speed.
- The smooth arch let a ball follow it all the way round and down the left wall into the
  outlane, where the flat table's 28 corners had knocked it off the wall; a rubber on the
  wall above the outlane turns orbit balls in towards the inlane, leaving room for a ball
  from the playfield to reach the outlane.
- The ramp's lip first stood over the right inlane guide's top, which threw balls over the
  slingshot; its end moved over the middle of the inlane, and the inlane walls stand 46 mm
  (as a machine's metal inlane walls do), so every ramp shot from 1,800 to 2,700 mm/s drops
  into the inlane. At 1,200 and 1,500 mm/s the ball climbs 29 and 53 mm and rolls back out.
- Flippers turn at 30 radians a second (a real one's 60 degrees in about 35 ms); a shot off
  the left one leaves at 2,700 mm/s.

The robot over ten games: 40 s and 151,347 points a game (the flat table: 68 s and
50,356), no ball outside the table, none stuck, the energy brake acting twice in all;
1.15 ms of physics a 10 ms tick on the build computer. In the ARM build in a virtual machine
on a Raspberry Pi 4: 1.45 ms of physics a tick (290 bodies, one core) and 17 ms a picture
at 692 by 655 on four cores. Nudging (N or the Up arrow) jolts
the balls and shakes the picture; V shows the whole machine three quarters on, with the
backbox showing the dot-matrix display drawn into its glass.

Starbase Breach (`games/shooter3d.rs`) uses the core directly: the deck is one mesh (a
wall face wherever something solid meets open floor, a floor and a ceiling square over
every open place), every square showing its part of one sheet of the game's 64-pixel
textures (the nearest pixel, as they were meant to be seen). Each frame the squares in
front of the player are sorted nearest first and drawn in one call, so a room behind a
wall is rejected by depth before it's coloured; the light is the ray caster's (dimmer
with distance, walls facing up and down the map a little darker), worked out at each
corner. Robots and pick-ups are boxes, drums and balls gathered into one mesh a colour,
lit facing the player. About 12 ms a picture on one core at 512 by 333 (the ray caster
drew 320 across). A robot's pieces are bodies in a small `rigid3` world with a floor;
one that gets into a wall square is sent back the way it came.

Its doors (2026-12-08). A report from a real PC, of open doors shutting and keeping the
player from going on or going back, could not be made to happen with a scripted player in
the harness: each of the 34 doors from both sides, on and off line, standing in the
doorway (1,224 passages), and nearly three hours of wandering play with the robots awake, never
left him held. So the rule was changed to one that can't do it, whatever the cause was. A
door opens for whoever walks up to it (the first thing within a square and a half the way
he is moving, forwards or backwards; Space and E still open it), stays open while the
player or a robot is within 1.3 squares of its middle and a second and a half after the
last has gone, and one that is shutting opens again for whoever comes near. With a player
who never presses Space: the same 1,224 passages, none failed; 2,733 doorways walked
into while wandering, never held, and no door shut within a square of him.

Sudoku takes 59 to 65 ms and the card tables 70 to 100 ms a picture on that one core (the
cards cover most of the table). The games' rules were not touched. A harness outside the
tree compiles these files with the real canvas, fonts, `g3d` and `math` on the build
computer, plays moves and writes the pictures, which is how they were shaped without a
kernel build for every look.

## A pool (2026-12-11)

The two glass-tank scenes ("Pouring water": drops; "Waves in a tank": columns along the
tank) looked rough (a flat blue slice seen through the glass) and were replaced by one:
"A pool" (`sim/pool.rs`), a tiled basin 1.6 by 0.9 m set into a terrace, seen from above.

- **The water**: `math::basin`, the shallow-water equations both ways over a flat floor,
  128 by 72 columns (1.25 cm), on a staggered grid (Müller's height-field water, 2008):
  speeds carried along with the water (looked up where it came from), sped up down the
  surface's slope, then each face passing its upstream column's water, a column never
  giving more than it holds. No water is made or lost, no depth goes below zero, still water
  stays still. Each row on a core of its own (3.7 ms a frame on four of the Pi's, 9 short
  steps; 9 ms in the app under KVM). `mathtest basin` (5 checks): still water; the pool's
  first slosh 2.284 s against 2L/√(gh) = 2.285 s; a pebble's ring going out at 1.360 m/s
  against √(gh) = 1.401, the same along x and y, within 4% along the diagonal (a dent
  narrower than three columns made squarish rings: the pebble, rain and pour dents are
  2-3.5 cm); water kept to a part in 100,000. What it doesn't do: a dam let go onto a dry
  floor gets the depth where it stood right (0.4575 m against Ritter's 0.444) but its front
  runs well behind (2.2 m out after 1 s, Ritter 5.3): this way of working the water out
  doesn't keep its momentum. `math::shallow`'s Kurganov-Petrova scheme is the one for that
  (it stays, for the beach); the pool is never dry.
- **The light**: the surface drawn with a shader of its own: the normal from the water's
  slope plus a breeze's small ripples (four sines, 3-9 cm), Schlick's Fresnel, the sky or
  the walls above the water mirrored (the reflected ray followed to the wall it meets), the
  sun's glint where the walls don't shade the water, and through it (Snell) the floor or a
  wall reached by the bent ray (or a toy, as a ball), the water taking red out by the path
  (0.9, 0.16, 0.10 a metre) and giving back its own colour. The caustics: every corner of
  the surface refracts the sun and is followed down to the floor; each little patch lands as
  a patch of floor, brighter by how much smaller it lands (its area against the patch's),
  added up on a 256 by 144 picture of the floor (each patch filled as two triangles) and
  softened. Corners the walls keep the sun from land nowhere: the walls' shadow falls on the
  water and the floor. Night: two lamps in the long walls (inverse square, through the
  water), the moon's caustics fainter. 83 ms a picture in the app under KVM at 604x437.
- **The toys**: ducks and beach balls float at the water's level (a damped spring to it),
  lean with its slope, drift with it and slide down its waves, push it along where they move
  through it, bump into each other and the walls; dropped in, they splash.
- **QEMU** (ARM KVM, 800x600, `open=Experiments`): the list's "A pool" at (60, 165); the
  buttons along y = 67: Again 247, Rain 321, Pour 391, Waves 469, Slosh 549, Ball 619, Light
  705. `mathtest scene pool|poolevening|poolnight|poolpour|poolwaves|poolslosh|poolrain|
  poolball out.ppm [w h seconds]` draws it on the build computer.

## The Experiments in 3D (2026-12-08)

All nine experiments (ten since 2026-12-11: "A beach" added, and "A pool" in place of the two glass-tank scenes) are now drawn in 3D on the same stage as the games. The stage moved
from the games' `stage.rs` into the 3D core (`src/g3d/stage.rs`), free of the kernel: it hands
its picture over as pixels (`show_into`) and takes its clock from the kernel (`set_clock`),
so `tools/mathtest` draws the scenes on the build computer with the real stage
(`mathtest scene <name> out.ppm`). The games keep a thin `games/stage.rs` (the canvas side).
The stage gained what the scenes needed: `draw` with a shader of the scene's own (the pond's
water, the coat on the ball); `shadows`, many things' shadows marked in a mask first and each
pixel darkened once (whole solids could not be given before: their faces overlap in
shadow, and darkened twice they speckled); `behind` (the ground drawn, then forgotten by
depth, so shadows needn't be told from it at a distance); `facing_point` (moving a thing at
the depth it was picked up at); pictures that repeat (`Look::tiled`); and `g3d::mesh`'s
`icosphere`. What the scenes share is in `src/sim/view.rs`: a solid's mesh from its faces,
the line of sight into a convex solid, sticks between two points, wood and grass, and
glowing things added to the light (halos, trails, ribbons).

What each became, and the mathematics it needed:

- **Blocks and balls** moved from the plane (`rigid`) to space (`rigid3`): a tower of 45
  wooden blocks laid crosswise, a pyramid of 55 cubes, 30 dominoes along an S, a bridge of
  14 planks each hinged to the next at both sides (two pins, so it swings but doesn't
  twist), Newton's cradle with each ball on two rods to the frame, and a shower of solids
  (balls, boxes, stones and cans as hulls of points, pyramids). Boxes have every edge
  bevelled, in the physics as well as the picture. The hand moves the held place towards
  the pointer a tenth of a second behind and leaves the body free to turn, so it hangs from
  where it's held. The tower settles and sleeps within 3 s.
- **Cloth, rope, jelly** in space. The flag's wind is now a sail's: each triangle pressed by
  half the air's density times its area times the square of the wind across it, and
  dragged a little along it, on cloth of a quarter of a kilogram a square metre. (The old
  wind pushed with the triangle's area as if a particle weighed a kilogram: about four
  hundred times too weak, so the flag only hung.) `pbd` gained tetrahedra keeping their
  volume (each corner's gradient the opposite face's area along its normal) and a jelly
  block cut into five tetrahedra a cube, alternate cubes mirrored so faces agree; and
  friction as positions (Macklin and others, 2014): pushed back out of the floor by a depth
  d, a particle's sliding along it is undone up to the friction times d. Checked: a dropped
  block keeps 99.9% of its volume at rest and 97.6% at the worst moment of landing; on a
  20-degree slope with friction 0.5 a particle doesn't move, on 35 degrees it slides 3.218 m
  in 2 s where Coulomb's law gives 3.214.
- **Spots and stripes** on a ball: `rd::OnSurface`, Gray and Scott on a mesh's corners with
  the cotangent Laplacian. With each corner's area a third of its triangles', spreading the
  height up the ball came back as a multiple of itself only to within 14.5% (the
  icosphere's triangles change shape near its twelve five-way corners); with Meyer and
  others' mixed (Voronoi) areas, to within 0.5%. The weights are scaled so a corner's add up
  to 1 on average, as the grid's do, and the patterns come out the same size in corners. A
  leopard's coat grows 33 separate spots on 10,242 corners; the shader mixes the chemical
  between corners and decides the colour at each pixel, so spots stay sharp.
- **Planets** in space: `orbit` is three-dimensional (the turning a vector), with `tilted`
  for an orbit's inclination about its line of nodes (Rodrigues' formula). An Earth tipped
  30 degrees comes back within 5e-5 AU after a year with its tilt kept exactly. Each globe is
  lit from where its suns are (the stage's light set per planet, the suns' pulls added by
  one over the distance squared); the comet's tail points away from the Sun, longer nearer
  it.
- **The pond** seen from its side: its surface is drawn by a shader that follows the light
  at each pixel: the slopes and the caustics' light from the wave heights (as before), then
  the reflected ray against the sky with Schlick's Fresnel (two parts in a hundred looking
  straight down), the sun's glint as a small mirror image (a high power of the angle), the
  refracted ray to the floor or a wall, and the water taking each colour by Beer and
  Lambert over the path's length. The grass, stones and their shadows are drawn once and
  kept; a picture starts from them (25 ms instead of 69 on the build computer). A pebble
  throws up drops that fall back and make rings; rain falls as drops.
- **The Mandelbrot set** as a landscape: the counts' logarithm averaged over a grid of 240 by
  180 (half while moving) for heights, from the least to the 97th centile so a few slow
  points don't flatten the rest; the colours at 1024 by 768 as the model's picture; a click
  found by stepping along the line of sight until it's under the ground.
- **Water in a tank**: the same two-dimensional drops, now in a narrow glass tank (as a wave
  flume is, where water moves only along and up and down): the field as a picture on the
  front, the top of the water as a strip across the tank, the tank tipping as gravity
  swings.
- **The sandbox**: 112 by 84 by 48 cubes with the old rules in three dimensions (eight ways
  round to slide) and wet sand: water soaks down into dry sand, wet sand slides only where it
  would drop two cubes (twice as steep), and water runs on what's wet. Only the faces that
  show are drawn. (Without soaking, water poured on sand lay scattered a cube deep all over
  it.)
- **Ink** in a dish on a table, the ink's picture worked out at three pixels a cell and laid
  on the water; the screensaver keeps the flat picture across the whole screen.

Surface tension in the tank was tried and left out. The pond has it exactly (in water's
dispersion relation); the tank's drops have none (they are only ever pushed apart). Two
ways were tried, each measured on a strip of water three times as long as wide with no
gravity, which surface tension pulls round: Akinci, Akinci and Teschner's forces (2013)
and Macklin and Müller's own, letting a drop's pressure pull where it has too few
neighbours. At the tank's spacing (0.56 of a drop's reach, under two drops a reach) neither
behaves as surface tension: Akinci's curvature force puts energy in (the strip flew apart
faster than with nothing, drops reaching 9 reaches a second against 1.6), and cohesion of
either kind holds the water together but stiffly (the strip still 2.5 to 2.9 times as long
as wide after 20 s, and the tank's dam settling 10.6 deep against the 9.7 its area makes).
At 0.3 apart the pressure's pull does behave so (the strip round to 1.08 and as compact as
a round drop, no drop astray), but the tank then has 3.5 times the drops each with 3.5
times the neighbours: 116 to 130 ms a frame on the build computer against 14, too slow for
the Pi. A drop's wobble against Rayleigh's formula could not settle its strength either: at
these sizes the drops' own jitter is as large as the wobble.

In the ARM build in a virtual machine on a Raspberry Pi 4 (KVM, four cores) at 828 by 605,
a step and a picture: ink 5.6 and 46 ms; the pond 1.2 and 24; the tank 15 and 44; the flag
2.5 and 34; the coat 10 and 53; planets 17 ms a picture; the sandbox 6.5 and 77; still
blocks and a still Mandelbrot landscape are shown again without being drawn once their
edges are smoothed. On the build computer (the same Pi, four threads) at 840 by 600:
blocks 2 to 4 ms and 23 to 30 ms; the flag 2.1 and 27; jelly 2.5 and 22; the coat 3.8 and 33;
the pond 1.1 and 25 (840 by 700); the tank 13 and 38; the sandbox 5.2 and 62; ink 4.3 and 43;
planets 12 ms a picture; the Mandelbrot set 76 ms when the view changes at full size, 41 ms
while it dives. `mathtest experiments` runs only the experiments' 21 checks.

### A beach (2026-12-11)

`sim/beach.rs`, to show two ways of doing a sea and four lights on one beach: 60 m of shore
across (the open sea at 0, the water's edge at 42 m, a slope of 1 in 15 under the sea and
1 in 9 above it, a sandbar at 27 m higher in some places than others) by 40 m along,
repeated along the shore as far as the eye sees; the far sea out to 2.4 km joined to it.
Surf is 40 strips of 160 columns of `shallow` over that floor (on all the cores), the sea
coming in at the left as three waves of 8, 7.1 and 5 seconds leaning across the shore.
Each strip on its own ran up the sand differently from its neighbours and the water's edge
was a staircase; water now passes between neighbouring strips, from the higher surface to
the lower, a share each step (as fast as a wave crosses a strip), with its flow: the edge's
step from strip to strip went from 1.1 columns on average to 0.45. Foam is made where a
front is steep and fast and where the swash runs thin and quick, carried with the water and
fading; the sand darkens where it's been wet and dries over half a minute. Swell is six
waves added up at every point, each at deep water's speed for its length, through the
floor as if it weren't there. The sea is drawn by its own shader, as the pond's is: Schlick's
Fresnel against a sky of the light's colours, the sun's glitter as two lobes (tight close
by, wide far off, where each pixel covers many small waves), the sand below through Snell's
law with the sea taking red out by Beer and Lambert (0.45, 0.075 and 0.05 a metre), the
deep sea's own colour scattered back, and foam as lace. The sky is a dome of glowing bands
in the same colours (`view::glow`), with the sun or the moon and, at night, stars. The
stage gained `camera_range` (the near and far planes chosen: the horizon is 2.4 km off).
Drops were not made a third choice: the tank's drops are 2 cm apart, and a beach's sea in
them would be millions. On the build computer (the Pi, four threads) at 840 by 580, surf
1.2 ms a step and 60 ms a picture, swell 60 ms a picture; in the ARM build in a virtual
machine on the Pi (KVM, four cores) at 604 by 437, about 120 ms a picture (the Experiments
are an app now, built for size, and pictures there take about twice the build computer's
time: ink 44 ms at that size). The pixels' ripples, sand marks and lace use the quick sine
(`math::trig`, 54 to 45 ms a picture against `libm`'s), and the sand's mesh is made once.
(Floors in `shallow` first made the tank's columns 1.7 times slower, 0.6 ms a frame: a
face's sums were in closures the compiler didn't inline; as a function marked to be
inlined they're back to 0.35 ms.) `mathtest scene beach`
(and `beachnoon`, `beachsunset`, `beachnight`, `beachswell`, `beachswellsunset`) draws it.

## Writer and Spreadsheets (2026-12-08)

Asked to complete more of the document and worksheet editors, "with maths, making sure most
of what they can do is usable", the first thing done was to measure usable: a check
(`tools/edittest`) that every control is on screen, inside the window, not covering
another, at least 24 pixels square, with its words fitting, at the editors' own window size
(820 by 520) and three larger ones, in every tab, with every menu and dialog open; and
that each one does what it says when it's clicked. It found Writer's second toolbar row
1,214 pixels long: in its own 820-pixel window, and even full screen at 1024, Page break,
Picture and Table were past the right edge, unreachable. Both editors' toolbars are now in
tabs (Writer: Home, Insert, Page, and Table in a table; Spreadsheets: Home, Insert, Data,
View) and wrap onto more rows, a group's buttons (−, the size, +) and the tabs kept
together; menus are kept inside the window. 235 checks pass, the first 115 of them the
layout; the rest drive the real editors (the same files the kernel builds, with the
desktop's shell stubbed) as a person would.

Spreadsheets:
- **Charts** (`src/doc/chart.rs`, drawn by `src/chartdraw.rs`): a chart is a kind, a
  title and series of references (`Sheet1!$B$2:$B$9`), so it follows its numbers, and
  moves with its cells when rows and columns go in or out (the references through the
  same code formulas use). Made from a selection as Excel makes one: a top row with no
  plain numbers names the series, a left column of words or dates gives the categories,
  series run down the columns unless the block is wider than tall. Axes run in round steps
  (`math::scale`: Heckbert's nice numbers, 1, 2 or 5 times a power of ten, as many as fit
  at about 40 pixels each) from zero when the numbers are all on one side of it and the
  smallest is under 5/6 of the largest (Excel's rule); category labels that wouldn't fit
  are thinned to every n-th. A trend line is `math::linalg::line`'s least-squares line,
  with "y = 155x + 1125 R² = 0.8833" (checked by hand). Kept in .xlsx files as DrawingML
  (`xl/drawings`, `xl/charts`, linked through each part's own .rels), which openpyxl reads
  back with the same kind, series, trend line, title and place; charts Theos doesn't draw
  come in as the nearest kind. A printed sheet's page breaks move to before a chart that
  fits on a page, so it prints whole.
- **Filling** (`src/doc/fill.rs`): the fill handle and Series down/across carry the first
  cells on: numbers along their least-squares line (1, 2, 4 goes on 5.33, 6.83, as
  Excel), one date a day at a time, dates on the same day of the month by months (the 31st
  of a short month its last day), "Item 1" and "Q5, Q10" by their step with leading zeros
  kept, day and month names in the case they were typed, formulas moved, anything else
  repeated. Ctrl+D and Ctrl+R copy, as in Excel.
- **Cells**: italic, underline, strikethrough, sizes, borders and wrapping; rows as tall as
  their biggest or most wrapped text (worked out from the text, or set by dragging the
  row's edge); frozen rows and columns. All kept in .xlsx files (Excel's ht, customHeight,
  pane xSplit/ySplit); openpyxl reads them back.
- **Functions**: 93 more (267), in `src/doc/formula_more.rs`, a child of the evaluator
  sharing its arguments' handling: whole numbers, number bases and Roman numerals, more
  statistics (skewness and kurtosis by Excel's sample formulas, covariances, PERCENTRANK
  between neighbours), exponential fits (LOGEST and GROWTH: the least-squares line through
  (x, ln y)), working days with holidays, ISO weeks, YEARFRAC's bases, SUBTOTAL leaving out
  other subtotals, depreciation (DB's rate rounded to three places, as Excel's), loan sums,
  ROW and COLUMN of the cell the formula is in. Each against the examples in Excel's own
  help (where a figure there disagreed with Theos's, it was worked again in Python: Theos
  was right each time, the help's figure rounded or misremembered). A table of help
  (`src/doc/fnhelp.rs`: what each takes and does, and its kind) feeds the offers while a
  formula is typed and the list of functions; doctest checks it covers exactly the names
  the engine knows, and that every one of them answers (none is #NAME?).

Writer:
- **Equations** (`src/writer/eq.rs`): the linear form (Word's, with TeX's names) parsed
  into fractions, scripts, roots, big operators and growing brackets, then laid out as
  boxes (width, height, depth) of text and lines in points: relations 5/18 of an em apart,
  binary operators 4/18, the maths axis at 0.26 em, scripts at 70%, a fraction's parts at
  90% then 80% deeper, tall brackets drawn as strokes. Drawn on screen, into PDFs (a
  stroked polyline added to the PDF writer) and kept in .docx files as Office Math; ten
  sample equations go to Office Math and back to the same equation.
- **Fields**: a character standing for the page number, the number of pages, the date, or
  a table formula. A formula is worked out by building a workbook from the table (A1 the
  top-left cell), turning ABOVE, LEFT, BELOW and RIGHT into the range of numbers that way,
  and asking the spreadsheet's engine, so a table can use any of its functions. Kept as
  Word's simple fields, read from simple and complex ones (other fields keep their text).
- **Table of contents**: paragraphs marked as its entries, made again from the headings
  (with the page each is on in the last layout) after every change, laid out at most three
  times when the new lines push headings onto other pages; a contents line's tab runs to
  the margin with dot leaders. Written as Word's TOC field with its TOC Heading and TOC 1-3
  styles and a right tab with dots, so Word shows it and can update it.
- **Pages**: paper size, sideways pages (w:orient), margins, a header and a footer (each a
  line with fields, in its own part), undone like any change.
- **Symbols**: `fonts/NotoSansMath-Symbols.ttf`, Noto Sans Math cut to its symbol blocks
  (117 KB of the 1 MB), is where any character the text fonts lack is drawn from, on
  screen and in PDFs (the text is split into runs by the face that has each character).
  The fonts' lock isn't re-entrant, so a document's equations are laid out before its text
  takes the lock.
python-docx reads the files back: the page size, header and footer with their fields, the
contents' styles and TOC field, a table with its formula field, an equation as Office Math.

## Drawing quickly, memory and the graphics card

Measured in the ARM build under QEMU at 1024x768 (the debug kernel `test.sh` boots, which is
several times slower at pixel work than the release kernel on the stick: the menu's first
frame took 32 ms in the one and 6 ms in the other):

- **Costly steps remembered** (`Canvas::remembered`): frosted glass and soft shadows are
  drawn again only when the pixels they read change (a hash of them, four chains at a time,
  about a third of a nanosecond a pixel), else what they left is copied back. A redraw with
  the Applications menu open: 41 ms before, about 6 ms while what's behind it stays the same.
  A shadow remembers only the band it changes.
- **Pixels mixed four at a time** (`math::px`): exactly as one at a time (every weight checked
  in mathtest), three channels in two multiplies one at a time, or 16-bit lanes of SSE2 and
  NEON for rows: text, sheets laid over, shadows, glass. A row of glyph coverage 3.1 times
  quicker than the loop it replaced. Glass built afresh: its rows blended from rows of the
  small picture stretched once (15 ms to 2), 27 ms to 16.5 in all; shadows' weights from a
  column and a row weight except at the corners (9 ms to 5).
- **Overflow checks** stay on in the release kernel, so a plain sum in a pixel loop pays a
  check each time and can't use the vector registers: hot loops walk slices side by side
  (no sums of places) with wrapping arithmetic. The blur's lines this way: 2.9 ms to 1.9 on
  the host for the glass's three planes.
- **What changed, found once** (`math::diff`): the screen's comparison with what it sent last
  (row by row, only where the desktop says it drew) also fills the turn's map of changed
  tiles of 16 by 16, which the others use instead of looking again. A second monitor showing
  the same looks only at those tiles (every 256th picture whole, and a miss would be logged);
  the Recording Studio takes only those pixels (41 KB a picture where it took the whole 3 MB
  screen, in QEMU at 1024 x 768), follows them through its scene, draws only those parts
  again (32% of the pixels in that recording) and has the coder look only at those blocks,
  which keeps a 64-bit fingerprint of each instead of a copy of the last picture (every 60th
  picture is drawn whole and every block looked at: no block missed in that recording). The
  same 15 seconds took 33 ms a picture before and 10 ms after, with 73 pictures sent again
  while the coder caught up and then 4. On the Pi 4 (mathtest) a 1080p screen is compared
  tile by tile in 4.4 ms, and every tile's fingerprint made in 2.2 ms (one pass along the
  rows; 10.2 ms tile by tile). The frosted glass's memory hashes areas with the same
  fingerprint.
- **Only the window in front drawn again** (`Desktop::draw_top_body`): when all that happened
  is plain typing into it (no Ctrl, Alt or Windows key) or the pointer moving or the wheel
  turning over it (and its list gliding), and a fingerprint of everything else on the
  screens (`frame_key`: the windows, their titles, menus, messages, settings, the clock) is
  the same after as before, and nothing is over it (no menu, message, keyboard on the screen,
  reading bar, a taskbar's glass within reach). Typing in Notes: 11.8 ms drawing and 5.3
  sending a key before, 3.4 and 3.4 now; the screen pixel for pixel what drawing everything
  gives (checked against it).
- **The heap's big blocks** (`tlsf.rs`, a two-level segregated fit allocator) in place of a
  first-fit list: the same few steps however broken up the heap is (the list walked every
  gap), growing a buffer in place when the space after it is free. `tools/heaptest`: 1.5
  million random allocations, frees and resizes (16 bytes to 8 MB, lined up to 64 KiB, the
  heap run out of room 220,000 times), every block's contents checked, the heap walked and
  checked every 25,000 steps, one free block again at the end; on a heap in pieces 0.74 us a
  step against the list's 196 us. The small pool below 4 GiB for older devices uses it too.
- **Video pictures to the screen** (`videos.rs`): each output row's two source rows blended
  at the source's width, each column's samples gathered, then the colour worked out over the
  row at once (the same pixels): 480x360 to 798x598, 4.1 ms to 3.4 in the release kernel; on
  one host core 7.5 to 4.45.
- **The natural voice's exp, tanh and erf**: measured at 2.3% of its time (the convolutions
  77%), so they're left exact: a quicker version couldn't be heard to help, and would change
  the voice.
- **The graphics card's own help** (Intel, Sandy Bridge to Broadwell; not tried on hardware:
  QEMU has none): the night light by each pipe's colour table (`intel::set_night`: only if
  every screen is the chip's and each table is in its ordinary 8-bit mode, read back as
  written; else the pixels are warmed as before); the pointer by the pipe's pointer plane
  (`intel::cursor_*`: a 256 by 256 picture from the same shapes, trusted only once the engine
  says it's showing it; boot option `cursor=software` keeps it drawn); and the second monitor
  Theos lights shown from two pictures in turn (`Screen::set_flip`, `intel::second_flip`: each
  frame drawn into the one not shown, the rows changed a frame ago sent to it too, shown from
  the next refresh: no tearing). Boot option `testflip` tries the two pictures in ordinary
  memory on the first screen: the same pixels as one picture in every screenshot compared.

## The look: glass, light and motion

How the desktop's surfaces are drawn (`src/gfx.rs`, `src/icons.rs`, `src/desktop.rs`):

- `Canvas::glass(x, y, w, h, r, tint, alpha)`: frosted glass over what's already drawn in a
  rounded rectangle. What's behind is averaged down to a quarter of the size, blurred there
  (three box blurs, as smooth as a Gaussian), its colours lifted towards white (dark glass:
  taken down) and made a little richer, the tint laid over at `alpha`, all worked out on the
  small picture; the screen's pixels then only blend its finished colours (bilinear), with a
  fine darker edge and a light line along the top. The dock (tint `GLASS` at 118), the
  Applications menu (152), the small menus (170), dark notices (`DARK_GLASS` at 190), title
  bars (178 in front, 215 behind) and dialog backdrops (black at 110 to 120, r = 0). A whole
  redraw with the Applications menu open took 43 ms on a Raspberry Pi 4's processor (QEMU's
  ARM machine under KVM, 1024 x 768, four cores); the log says it once
  ("display: a redraw with the Applications menu open took ..."), for a real PC's figure: on
  the Latitude E6530 (2012, 1920 x 1080) 31 ms, 1 ms of it sending the picture to the screen. In
  the PC emulator on the Pi (x86 emulated on ARM, far slower) the first blur at full size cost
  3.8 s a frame, at a quarter of the size 0.46 s.
- `Canvas::elevation(x, y, w, h, r, level)`: two shadows from a light above, a wide soft one
  cast down and a close one where it nearly touches (1: a button, 2: a menu or the dock, 3:
  the Applications menu, 4: the window in front or a dialog).
- `icons::tile` lights each app tile as a cushion (a bevelled edge, a gently domed face, light
  from above-left, a highlight on the bevel facing it); `icons::lit` paints each icon once
  (on black and on white, for its transparency), finds its symbol where it differs from the
  bare tile and gives that a fine shadow, and keeps it; every icon drawn after comes from
  there (`icons::draw`, `icons::image` for the smaller sizes).
- Fading in: `Desktop::draw` notes what's newly there (a window opened or brought back, the
  Applications menu, the right-click and dock menus, the power menu) in `appear`; while it
  fades (`FADE`, 140 ms) what was under it is kept (`Saved`) and mixed with it, quick at
  first and settling (ease-out); `busy()` keeps the main loop from idling meanwhile (it can
  otherwise sleep through several timer ticks, and the fade would stall on its first frame).

## Apps that run separately (`apps/`)

Most of Theos's apps are part of the kernel. An app can instead be a program of its own,
which the kernel's app engine runs in its own address space at the processor's lowest
privilege, alongside the desktop on a free core (`src/user.rs`; how it works is in
[hardware.md](hardware.md), "The app engine"). Such an app can't take anything else down
with it, and everything it had is handed back when it ends. The Calculator, the six games,
the Recording Studio, Experiments, Show me how, Mail, the Camera, the Voice Recorder, the
Clock, the Calendar, Notes, Contacts, Photo Frame, Music, the Sound Editor, the Video
Editor, Photos, Videos, the 3D Viewer, the 3D Editor, the document apps (Writer, PDF, the Text Editor, Paint, Spreadsheets) and the reading apps
(Books, the Encyclopedia) are.

- **Where things are.** `apps/sdk` is the library an app is built with; `apps/calculator`,
  `apps/games`, `apps/studio`, `apps/tools` (Experiments, Show me how, Mail, the Camera,
  the Voice Recorder, the Clock, the Calendar, Notes, Contacts: one program, started for one
  in each window), `apps/docs` (the
  document and reading apps, likewise), `apps/media` (Music, the Sound Editor, the Video
  Editor, Photos, Videos) and `apps/models` (the 3D Viewer and the 3D Editor) are apps; `src/appabi.rs` is the agreement between an app and the
  kernel (the calls, the events, where an app's memory is), one file that both sides
  compile. `apps/app.ld` puts a program at the address every app starts at. The games'
  source moved from `src/games` to `apps/games/src/games`; they're built with the kernel's
  own `src/g3d`, `src/gfx.rs`, `src/font.rs` and `src/math`.
- **Building.** Nothing extra: the kernel's `build.rs` builds `apps/` for the same kind of
  computer (into `target/apps`) and the kernel takes the programs in. By hand, from
  `apps/`: `cargo build --release` (PC apps), or with `--target aarch64-unknown-none`.
  A change to anything an app is built from (the kernel's drawing or maths files too)
  rebuilds the apps and then the kernel.
- **Writing one.** `#![no_std]`, `#![no_main]`, implement `theos_app::App` (`draw`, and as
  needed `press` (with which button), `drag`, `release`, `key` (every key down and up),
  `wheel`, `frame`, `focus`), and end with `theos_app::main!(|| your app)`; the crate's
  `build.rs` is `apps/calculator`'s. `alloc` works, from any core. Draw with
  `theos_app::gfx` (the kernel's own `Canvas`, fonts included): the loop hands the finished
  picture over. Ask for frames with `theos_app::frame_in(ticks)` (1 while animating),
  spread work with `theos_app::parallel` (or the kernel's names, `smp::run` and
  `math::par::run`), keep files with `read_file` / `write_file` (only those its `Program`
  lists), play sound through the `hda` stand-in. A built-in app's source builds as it is
  when what it uses from the kernel has a stand-in: re-export them from the app's root
  (`pub use theos_app::{cpu, gfx, hda, ...}`), as `apps/games/src/main.rs` does. In the
  kernel: its `Program` in `user::programs` (memory, files), a `user::Hosted` in the
  desktop where the app's own state was (`draw`, `on_press`, `on_drag`, `on_release`,
  `on_key`, `on_wheel`), and `Desktop::hosted` / `tick_hosted` know it.
- **What only some programs may do** (`Program::rights` in `user.rs`: the screen, sound
  coming in, the camera, hotkeys, saving videos, the person's files) is asked for with the
  calls in `appabi::call` from `SCREEN_ON` on; `Process::with_rights` refuses them to any other
  program. The library wraps them as `theos_app::{screen, camera, save}`, the input half
  of `hda`, and `theos_app::{library, usb, fs}`: stand-ins with the kernel's names
  (`Storage::list`, `read_file`, `save_file`, `Usb::sources`, `DirEntry` ...) that ask the
  kernel by `call::FS`, so code written for the kernel's file system builds unchanged. A
  `DirEntry` an app holds is a handle (its `first_cluster` is the number the kernel gave it,
  nothing on the disk); requests and answers are `appabi::wire` bytes, served by
  `user::Files` on the first core. Also for any app: `notice`, `open_app`, `hint`, `speak`,
  `settings_text`, `read_own` / `write_own` (a person's own files its program lists),
  `title` (the window's title), `recent` (for the "carry on" cards). Printing (the print
  right): `call::PRINTERS`, `PRINT_PAGE`, `PRINT`, as `apps/docs` uses them. An app that
  opens files implements `App::open` (`Open::Library`/`Usb` with handles, `Named`,
  `LookUp`: the desktop sends them with `Hosted::open`) and `App::changed` (storage or a
  drive came or went). For a double-click, compare `theos_app::event_ticks()` (when the
  click happened), not the ticks now. `App::closing` runs when the window closes (keep what
  needs keeping: the program ends straight after, and Theos ends it two seconds later
  whatever it's doing); `ring(text)` rings as an alarm does; `offer_undo(text)` shows the
  notice with Undo, and `App::undo` puts back what was deleted; `App::wheel_at` has where
  the pointer is. `status_all(busy, recording, awake)`: awake while something plays (no
  screensaver or idle sleep); `App::media` gets the media keys (Music); `open_in(app,
  file, folder)` opens a file the app has in another app. `App::hover` gets the pointer's
  moves with no button held (only Photos and Videos are sent them). A program may change only the
  settings its `Program::settings` lists (`call::CHANGE_SETTINGS`). A video player hands
  each decoded picture to Theos with `video_frame(frame, place)` and paints the place in
  `abi::VIDEO_KEY` (Theos puts the picture there: on the overlay plane, or converted on
  every core, only where the key colour is left), `video_off()` when it stops, and
  `fullscreen(on)` for the main screen to itself; H.264 through the graphics chip is
  `call::H264` (`apps/media` registers it as the player's decoder with
  `media::dec::set_h264_elsewhere`). Triangles through the graphics chip's render engine:
  `theos_app::render3d::{can, draw, free}`. An app that wants every move and button as
  they are (Blender's middle button, a move with none held) asks with
  `status_bits(status::MOUSE)` and gets `App::mouse` instead of `press`, `drag`, `release`
  and `hover`; with `status::CAPTURED` every move comes to it wherever the pointer is.
  `theos_app::heap_use()` says how big its heap may get. An app that draws only through its
  canvas's calls (never its pixels or its size directly) says so with `App::native`: at
  Settings > Size's larger sizes it then gets a canvas at the screen's own pixels with the
  layout's scale (`event::SIZE`'s `c`, `Canvas::with_scale`), still laid out in the same
  layout pixels, and its picture is placed as it is rather than enlarged. The desktop reads again a file an app saved when it keeps a copy
  (`Desktop::everyday_written`). The library has the kernel's image decoders and
  codecs (`image`, `imgfmt`, `media`, `video`), so pictures in a file are decoded in the
  app.
- **A new call.** Add its number to `appabi.rs`, serve it in `Process::call` (`user.rs`),
  and wrap it in `apps/sdk`. Serve it as if the app were hostile: look every address up
  with `Memory::read` / `write` (never use it as a pointer), bound every number before
  kernel code sees it, and remember it may come from any core: anything that only the
  first core may touch (storage, USB) goes through `DeskCall`, served by `Hosted::serve`
  from the desktop's tick.
- **Trying it.** `failtest=<ways>:<app> open=<app>` (below) has the app go wrong on
  purpose. The log says how each ended, and the heap's size before and after.
  `user: <app> closed: ...` gives its turns, calls, pictures, parts of shared work and how
  long they took.

## Testing in QEMU

`./test.sh --help` lists every option; `test.ps1` takes the same ones, written either way
(`--usb kbd mouse` or `-Usb kbd mouse`). The useful ones:

- `--events ...`: input after boot, e.g. `key:esc move:-560,-300 click shot:after type:Hello`
  (screenshots land in `test-out/`).
- `--wait-for "theos: desktop ready"`: go on as soon as a line appears in the serial log.
  Right after it the log says how long starting took, e.g. `theos: started in 545 ms (7475 ms
  after the computer was switched on)`: the first figure is from Theos's first instruction to
  the desktop, the second counts from the power button (the firmware and the boot menu come
  first). It's also in THEOSLOG.TXT on a real PC's stick.
- `--usb ...`: keyboard, mouse, read-only or writable USB drives, hot-plugging.
- `--internal nvme:<image>` / `sata:<image>` / `ide:<image>`: internal disks (`mkimg library`
  makes one with Theos storage on it); `sata=<serial>:<image>` / `nvme=<serial>:<image>` give
  the disk a serial number (Intel's RAID tells its disks apart by them; `tools/raidtest` uses
  this); `cd:<file.iso>` / `ide-cd:<file.iso>`: a CD/DVD drive with a disc in it (`mkimg iso`
  makes one from a folder).
- `--boot-stick <image>` / `--legacy-bios`: boot from a USB image like a real PC.
- `--sound`: a sound card whose output is saved to `test-out/sound.wav`.
- `--usb audio`: a USB sound device whose output is saved to `test-out/usb-sound.wav`.
- `--music DIR`: songs for the boot drive's `music` folder (like the demo songs; the
  development boot folder isn't a GPT disk, so to see them in Music boot a USB image with
  `--boot-stick`, or put songs in Theos storage with `mkimg library`).
- `--resolution WxH`, `--smp N`, `--cpu MODEL`. With `--arm`, any size (1600x900 for the
  README's screenshots): the firmware offers only 640x480, 800x600 and 1024x768, so test.sh
  boots at 1024x768 with boot option `res=WxH`, and Theos sizes QEMU's ramfb itself
  (`arch/aarch64/ramfb.rs`, through fw_cfg) as it switches the Bochs VBE card on a PC.
- `--acpi-table <file.aml>`: an extra ACPI table: `tools/acpitest/tests/qemu/battery.aml` (a
  battery that runs down) or `laptop.aml` (a lid that closes at 70 s, firmware brightness);
  they need `--smp 4` (the firmware's code runs on a second core).
- `--events shake`: the mouse shaken from side to side as quickly as a person does (the log
  says "theos: the mouse was shaken" when Theos makes the pointer big to find it).
- `--events power`: press the power button; `wake`: wake from deep sleep (QEMU offers S3
  with OVMF); `status`: print QEMU's run state ("suspended" while in deep sleep).
- `--cmdline "..."`: boot options, below.
- `--out DIR`: the log, screenshots, QEMU's files and the development boot folder go there, so
  several tests (with different boot options) can run at the same time.
- `QEMU_EXTRA="-machine pit=off"` (or `hpet=off`, `pic=off,pit=off`): a PC without the old
  timer, the HPET or the 8259 interrupt controllers, as "legacy-free" PCs are.
- `OVMF_CODE=.../OVMF32_CODE_4M.fd OVMF_VARS=.../OVMF32_VARS_4M.fd`: 32-bit UEFI firmware
  (Debian's `ovmf-ia32` package; `apt-get download ovmf-ia32` and `dpkg -x` do without
  installing it), which starts Theos through `EFI/BOOT/BOOTIA32.EFI`.
- `--cpu phenom` (or `core2duo`, `Opteron_G3`, ...): an older processor. The default one has
  no MONITOR/MWAIT (waiting cores halt and are woken by interrupt); `--cpu max` has.
- `--arm`: the 64-bit ARM build in QEMU's `virt` machine (USB keyboard and mouse, a plain
  framebuffer, the boot folder on a virtio disk; `--boot-stick dist/theos-pi.img` boots the Pi
  image); `--tcg` emulates the processor even where KVM is there, which `--cmdline
  uncacheddma` (the Pi 4's uncached DMA buffers) needs.

Boot options (`--cmdline`):

| Option | What it does |
|---|---|
| `keyboard=<layout>`, `keyboard2=<layout>` | The keyboard layout and the second one, by name with underscores for spaces (`keyboard=German keyboard2=Russian`), as if chosen in Settings |
| `open=<app>` | Open an app straight away, by its name with underscores for spaces (`open=Sound_Editor`, `open=Neon_Grill`): a screenshot of any app in one boot |
| `testmenu` | Open the Applications menu at startup, for a screenshot or to check its layout without a pointer |
| `selftest=rays` | The 3D core's four-wide tree of boxes (with SSE2 on a PC) against trying every triangle, 2,000 rays from all around a ring ("selftest: rays PASSED") |
| `selftest=grain` | The 3D core's grain filter, four pixels at a time with the processor's vector instructions (SSE2 on a PC, NEON on ARM), against one at a time on a made-up picture ("selftest: grain PASSED") |
| `testwifi` | The Printers app's Wi-Fi button and panel with four made-up networks (QEMU has no Wi-Fi chip): to look at the panel, pick a network and type a password; nothing is joined |
| `testprinter=ipp` (or `urf`, `pcl`, `pclmono`, `pclxl`, `ps`) | A pretend printer whose jobs are captured for checking (the driverless kinds show pretend ink levels) |
| `testscanner` | A pretend scanner with a glass and a two-sided document feeder holding two sheets; with `testprinter` too, the two are one printer-scanner (the Print and Scan tabs). The log shows what each scan asked for ("testscanner: scan from Feeder (both sides), ...") |
| `testphone` | A pretend phone with photos, a video and a document |
| `testcd` | A pretend CD drive with an audio CD in it (three short tracks, with CD-Text) |
| `secondtest` | The right part of the screen plays a second monitor (for the extended desktop) |
| `testcamera` | A pretend USB camera (moving colour bars, as uncompressed YUY2 pictures) for the Camera app and the Recording Studio |
| `testtouch` | Pretend touch-screen touches: a tap on the Applications button, a tap on Settings, then (4 seconds later) a swipe up in it, which scrolls it |
| `nodeepidle` | Idle cores only halt (no deep idle states; see hardware.md) |
| `nospeedcontrol` | The processor's speed left where the firmware set it (`src/cpuspeed.rs`) |
| `notickless` | A steady 100 Hz timer tick, counted, instead of the timer set for when Theos next needs to look |
| `testhealth` | Every internal disk says it is failing: Disks shows it in red and the desktop gives its warning 20 seconds after start |
| `testtouchpad` | A pretend ALPS touchpad's packets at start (QEMU's mouse stays a mouse): one finger moves the pointer about 400 pixels right, two fingers scroll down, the pointing stick nudges it on |
| `novbe` | Leave QEMU's graphics alone, so resolution changes are scaled as on a real PC |
| `soundtest` | Play a tone at start |
| `onecore` | Use only the first processor core |
| `legacytimer` | The timer from the old PIT and the keyboard and mouse through the 8259 PIC, instead of the local APIC timer and the I/O APIC |
| `testvmd` | QEMU's NVMe drives as if behind an Intel VMD controller (Rapid Storage) |
| `selftest=card` | With `--internal sd:<image>`: add a 300 KB file to the SD card, read it back and compare (logs "selftest: card PASSED") |
| `floodtest` | The same log line 500 times: the log keeps 40 and every 100th after |
| `saytest` | Two test sentences read aloud 20 seconds after start (with `--sound`, `tools/speechtest/hear.py` writes down what it hears) |
| `testsensors=nuvoton` (or `ite`, `fintek`, `msi`, `nct6775`, `nct6776`, `winbond`, `w83667`) | A pretend motherboard sensor chip with made-up readings (Settings > This PC) |
| `uncacheddma` | 64-bit ARM: use DMA buffers and the screen uncached, as on a Raspberry Pi 4 (only with `--tcg`) |
| `nonvidia`, `nolight` | Don't start the NVIDIA driver; don't light a second monitor |
| `testoptimus` | Ask the firmware for a second graphics chip's VBIOS (`_ROM`) with no such chip there (QEMU, with an extra ACPI table that has one) |
| `crashtest`, `straytest`, `msrtest` | Check the crash screen, stray interrupts and missing registers |
| `failtest=<how>:<app>` | Make an app fail when it next draws itself, to see only it closed (`guard.rs`): `how` is `panic`, `fault` (a read where there's no memory) or `hang` (never returns: closed after 20 seconds); the app by name with underscores (`failtest=hang:Clock open=Clock`). An app that runs separately (the Calculator and the games: `user.rs`) goes wrong itself, in its own program, and has seven more ways: `kernel` (writes into Theos's memory), `forbidden` (interrupts off and halt), `stack` (calls itself for ever), `nonsense` (a picture at an address of Theos's, a call there isn't), `greedy` (asks for memory without end), `parthang` (a part of work spread over the cores that never ends) and `partfault` (a part that reads where nothing is). Several ways with commas between are done one after another, the app opened again after each: `failtest=fault,kernel,forbidden,stack,nonsense,greedy,panic,hang,parthang,partfault:Mines open=Mines` |
| `nohibernate` | Don't offer Hibernate, and don't come back from a memory saved by it (start afresh; its file is kept) |
| `screentimetest` | Kids mode's screen time counts seconds instead of minutes (a break after 30 s, lasting 30 s) |
| `selftest=files` (with `selftest-delay=<seconds>`, `unlock=<secret>`) | Every file on every drive but Theos's stick read, with its size and CRC-32 in the log (as `selftest=raid`), that many seconds after start (for drives and cards plugged in later), BitLocker volumes unlocked first with the recovery key or password given |
| `selftest=copyto` (with `selftest-delay=<seconds>`) | On every USB drive and card Theos may add files to (FAT, exFAT, ext2/3/4, HFS+; give them as `--usb rwdisk:<image>`, or a card with `reader:` and `insert:`), a folder "Theos copy test" with four files added the way Files' Copy to adds them and, except on FAT, a 3.2 MB file a megabyte at a time as Backup adds big files; each read back and compared ("selftest: copyto PASSED"). Drives Theos only reads log why. Afterwards check the images with `e2fsck -fn`, `fsck.hfsplus -fn`, `fsck.exfat -n` |
| `selftest=drivecheck` | The real size of every USB drive and card but Theos's stick checked, as Disks' "Check real size" does, in one go at start-up ("selftest: drivecheck <name>: <verdict>"). `tools/fakedrive.py <image> --keeps 160M` (or `--wraps 128M`) serves an image to QEMU the way a fake stick would: give it as `--usb rwdisk:nbd://127.0.0.1:10809`; when QEMU ends it says whether the part that's really there is as it was |
| `network` | The local network switched on, as "Find network printers" in Printers does. With `./test.sh --net user` Theos gets an address from QEMU's own little network; with `--net socket,connect=127.0.0.1:9100` it's cabled to `tools/nettest/house.py run` (a router and a network printer-scanner in a virtual machine); `--nic e1000e` for the other Intel card |
| `selftest=raid`, `selftest=raidwrite` | Every file on the internal disks' other partitions (RAID volumes' too) read, with its size and CRC-32 in the log ("selftest: raid file ..."), for `tools/raidtest/run.py` to compare; `raidwrite` then sets up Theos storage on a RAID volume Theos may write to, writes a 3 MB file and reads it back ("selftest: raidwrite PASSED") |
| `testflip` | The first screen drawn into two pictures shown in turn (in ordinary memory, "shown" by copying), to check every change reaches both (as the second monitor Theos lights on Intel graphics now works) |
| `cursor=software` | The pointer drawn in the picture, never by the graphics chip's pointer plane |
| `oldscale` | Settings > Size's Large and Extra large drawn small and enlarged on the way to the screen, as before, instead of at the screen's own pixels (`Canvas::scale`): for comparing |
| `noengines`, `tryengines` | Leave the Intel graphics chip's blitter, video engine and render engine alone (`src/intelgt.rs`: nothing in `intelgt::Can` is granted); try them again although an earlier trial failed |
| `fakeengines` | QEMU: the processor plays the Intel blitter (its commands carried out as the chip would), so the desktop is put on the screen through the blitter's path: kept in the engines' memory, sent as rectangles |
| `selftest=graphics` | Graphics: OKLab and D65, a blur's spread, resizing, a mitred L through the rasteriser, a PDF's three kinds of join, a page found and flattened, glow, background blur, auto white balance, a highlight colour (logs "selftest: graphics PASSED (...)") |
| `selftest=sound` | Sound: a filter as its formula, BS.1770's loudness check, a tone resampled cleanly, slower at the same pitch, a click mended, everything turned up never past full (logs "selftest: sound PASSED (...)") |
| `selftest=retouch` | The Photos editor's Fix tab and noise reduction: a spot's cover found lined up with a pattern and blended in, a cover from brighter light meeting its edge, twenty specks of dust filled, a big spot built up from patches, noise taken out (logs "selftest: retouch PASSED (...)") |
| `selftest=experiments` | The Experiments' mathematics with this processor's vector instructions: no ink made or lost, nothing squeezed, the waves' energy kept, a pebble's rings even, a rope's links their length, a jelly's volume kept, water unsqueezed, a leopard's spots growing, Mandelbrot four at once as one at a time, the Earth's energy kept (logs "selftest: experiments PASSED (...)") |
| `selftest=people` | With a library: two people, each with notes of their own in their own file, a photo kept as a person's picture and read back, the PIN asked for after sleep (logs "selftest: people PASSED"; leaves the two people, so a reboot shows "Who's using the computer?") |
| `selftest=originals`, `selftest=kids` | With a library: edited photos' hidden originals survive renaming, moving and the bin; kids mode's lock stops family files being renamed, deleted or saved over (logs "selftest: ... PASSED") |

### The Recording Studio

The studio is a program of its own (`apps/studio`); its log lines come as `Recording
Studio: studio: ...`. The quickest is the ARM build under KVM on a Pi (near the Pi's own speed; the PC build in
QEMU on a Pi is too slow to code pictures as they come): build `target/pi` release, copy
`target/pi/aarch64-unknown-none/release/theos` over `target/aarch64-unknown-none/debug/theos`,
then `./test.sh --arm --no-build --smp 4 --resolution 1024x768 --no-boot-photos --cmdline
"testcamera open=Recording_Studio" --internal nvme:<library image>`. The studio opens full
size; at 1024 x 768 "Start recording" is at (793, 612) and the scenes' list starts at
(836, 92), 30 pixels a row. `--usb kbd mouse audio` adds a USB sound device (the ARM machine
has no HD Audio): play a song in Music (`open=Music`, a library with a Music folder; double-
click it at (102, 146)) and press `key:ctrl+alt+r` to record the computer's sound with the
studio closed. The log says what was recorded ("studio: 465 pictures (391 coded, 73 again
...)"); `mkimg exfat-get <image> "Recording ....mp4" out.mp4` takes the file out for ffprobe
and ffmpeg. `tools/videotest` checks the live encoder (bands, skipped blocks, pictures sent
again) against Theos's own decoder.

### Faster builds and tests (2026-12-11)

Why the PC build is slow to test here and the Pi's isn't: this computer is a Raspberry Pi 4.
QEMU runs Theos's ARM build under KVM, the Pi's own processor running Theos's code directly
(the desktop is up a second after Theos starts, 8 s after QEMU does), but it has to translate
every instruction of the PC build one by one (TCG): 30 s to the desktop, and pictures and
decoding about a hundred times slower. So whatever doesn't need a PC's hardware is best
tested with `--arm`, now at any screen size. Measured on the Pi 4:

- **Screenshots under KVM**: with the ramfb sized by Theos (above), the Books shelf at
  1600x900 with its 19 covers took 66 s from start to picture; on the emulated PC the same
  picture took about 20 minutes (the covers are decoded one by one).
- **The separate apps** (`apps/Cargo.toml`): built without link-time optimisation, in 16
  pieces, incrementally. A change to a file they share rebuilt all eight in 417 s with
  whole-program LTO (one core per app), 34 s now; they're 7% bigger (10.1 MB against 9.5) and
  as quick (the beach 124 ms a picture against 119 to 129, ink 46 against 44, in the app on
  the Pi under KVM). Thin LTO took 136 s and came out no smaller.
- **The apps' library no longer rebuilds for every kernel change**: its build script said
  "run again when anything in src changes", so every change anywhere rebuilt all eight;
  Cargo follows the kernel files each app builds in by itself. A change to `html.rs` now
  rebuilds Documents and the tools (9 s), one to the Experiments only the tools (2.5 s).
- **The kernel's release build**: rustc's parallel front end (`-Zthreads=4`, in
  `.cargo/config.toml` for Theos's own targets): after a one-file change 122 s instead of 165.
- **The test kernel without DWARF** (`debug = false` in the dev profile: nothing read it;
  crash addresses come from the symbol table, which stays): 33 MB instead of 63, which the
  boot loader reads through QEMU's emulated disk at every start. The emulated PC reaches the
  desktop 30.5 s after it's switched on instead of 37; a one-file change rebuilds it in 52 s.
- **Tried and left**: QEMU's multi-threaded translation for the emulated PC (`-accel
  tcg,thread=multi` with 4 cores) started it no sooner (37 to 40 s either way: most of that
  is the firmware and the boot loader, one core's work).
- **The push hook**: the two kernels built one after the other (both at once has restarted
  the Pi), and the release's files packed faster: `xz -3` instead of `-6` (80 s instead of 145
  for the 195 MB image, which comes out 1.5% bigger) and `zip -1` (17 s instead of 39).

## The Family Pack in the images (2026-12-11)

`tools/make-usb.sh` (and `--pi`) put the Family Pack (`~/.cache/theos-family/pack`, made once
by `tools/make-family-pack.py --no-zip`, which it runs if the pack isn't there) into the
stick's `family` folder, laid out as Theos storage is: `Photos/Family Pack`, `Videos`,
`Music/Family Songs`, `Books/Children's Books`. The boot partition is sized to what's on it
plus 128 MiB (`boot_mib`; 1.3 GiB with the pack, 4 KiB clusters above 256 MiB). At the first
start with storage, `src/family.rs` copies it in from the desktop's main loop, 512 KiB a step
(`Storage::begin_file`, `write_part`, `finish_file`: a file shows only once it's whole),
skipping names that are there already, and writes `Family Pack.txt` at the end. The zips in
the release leave `family` out (the pack is its own download for them). The pre-push hook's
boot tests use the images themselves with `test.sh --snapshot` (QEMU's `snapshot=on`)
rather than copying each first.

## The pre-push hook

Pushing `main` runs `.githooks/pre-push` (turn it on once per clone with
`git config core.hooksPath .githooks`; needs Linux, QEMU and a logged-in `gh`): it rebuilds the
USB images (the PC's and the Raspberry Pi's), boot-tests the PC's with UEFI and with an old BIOS
and the Pi's in QEMU's ARM machine (when `qemu-system-aarch64` is on PATH or in
`$QEMU_AARCH64`), and publishes them as the GitHub release
[`latest`](https://github.com/PadenJohnson/Theos/releases/tag/latest), so the download always
matches the code. Then, if a Theos USB stick is plugged in, `tools/update-stick.sh` puts the same
Theos on it (the PC's or the Pi's, whichever the stick has): only `boot/kernel` on its THEOSBOOT partition is replaced (copied in, checked, then
renamed over the old one; on an older stick whose 64 MiB THEOSBOOT has no room for two kernels,
written over the old one and checked; the stick's kernel has no symbol table, `mkimg strip`,
so it's 1.6 MB smaller, while the build's own copy keeps it for `mkimg sym`), the user's THEOS partition isn't touched, the log the stick carries
(THEOSLOG.TXT and the diagnostics saved with F12 then S) is copied to
`~/.cache/theos-stick-logs` first, and both partitions are unmounted at the end so the stick can
be pulled straight out. No stick: nothing happens. The script also works on its own.

What makes it quicker (since 2026-12-03): the two kernels build at the same time (the Pi's in
`target/pi`, so the two cargo runs don't wait for each other); the boot tests boot the images'
own kernels (`test.sh --no-build`) all at once, each in its own folder (`--out`, 768 MB each);
the images are compressed for the release once they've booted (alongside the boot tests, xz
on every core starved the emulated PC until the old BIOS's reads from the USB stick timed out,
2026-12-10); and the build script no
longer watches `.git/index` (which `git status` rewrites), which made kernels build from scratch
when nothing had changed. The release kernels build incrementally (`CARGO_INCREMENTAL=1`):
after a small change one takes about 40 seconds instead of nearly 5 minutes (measured on the
Raspberry Pi 4 the hook runs on), at the cost of code split into more pieces, which may run a
few percent slower; `THEOS_FULL_BUILD=1 git push` builds the usual way. Building release
kernels by hand, set `CARGO_INCREMENTAL=1` too, or the next push starts from scratch. Each step
logs to `test-out/` and the hook says how long it has taken so far.

## The boot loader (2026-12-11)

Theos starts with its own boot loader ([`loader/`](../loader), MIT licence, [what it does and
how](../loader/README.md)) in place of Limine, for every way Theos starts: 64-bit UEFI (behind
shim for Secure Boot), 32-bit UEFI, the Raspberry Pi 4's UEFI firmware and the old BIOS (an
MBR and a second stage before the boot partition, put there by `mkimg bios-install`). It
speaks Limine's boot protocol, so the kernel didn't change to be started by it, and sticks
made with Limine still start new kernels (the hook replaces only their kernel). Its settings
are `boot/theos.conf` (`theos.conf` at the top of the repository; older sticks have
`boot/limine.conf`, which it reads too, as does Theos when it writes a resolution to try).

What changed in the kernel: on a PC it starts the other cores itself when the loader leaves
them alone (no MP answer): their APIC IDs from the ACPI MADT (`firmware::local_apics`), then
INIT and STARTUP at the code that wakes them after deep sleep (`smp::start_others`, sharing
`restart_all`'s loop). With Limine it still takes the cores Limine started.

**Secure Boot**: the release images' kernels are signed (`mkimg sign-kernel`: Ed25519, the
signature in the last 128 bytes of the file) and the loader carries the public key
(`mkimg sign-loader`); with Secure Boot on it starts only a kernel signed with it. The secret
key is `~/.config/theos/kernel-signing.key` on the computer that builds the release, made
the first time (keep a copy: sticks made with a key start only kernels signed with it while
Secure Boot is on). Theos's updater refuses a kernel signed with another key than the
installed loader's. The details, and how shim's first-time approval was tested, are in
[secureboot/README.md](../secureboot/README.md).

Tests (each reached Theos's desktop):

| How | Command |
|---|---|
| 64-bit UEFI, the development boot folder | `./test.sh --smp 4` |
| 32-bit UEFI | `OVMF_CODE=.../OVMF32_CODE_4M.fd OVMF_VARS=.../OVMF32_VARS_4M.fd ./test.sh --smp 2` (Debian's `ovmf-ia32`) |
| The release image, UEFI and old BIOS | `./test.sh --no-build --boot-stick <copy of dist/theos.img> [--legacy-bios]` (as the hook does) |
| Secure Boot | `./test.sh --secure-boot --reset-secure-boot --boot-stick <copy>` with shim's key manager driven by `--events` ([the keys](../secureboot/README.md#tests)) |
| ARM under KVM | `./test.sh --arm --qemu <qemu-system-aarch64> --smp 4` |
| ARM at EL2, PSCI by SMC (as on a Pi 4) | `QEMU_EXTRA="-machine virtualization=on" ./test.sh --arm --tcg ...` |

Two things learned on the way: shim refuses a program whose section has no bytes in the file
but claims initialised data ("Section 2 is inside image headers"; the loader's zeroed
variables), so `mkimg add-sbat` marks such sections as uninitialised; and a PSCI call may
change x1-x17 (KVM zeroes x1-x3), which, not declared, lost the loop's place and started one
core of three.

## Trying it on a real PC

See [real-pc-guide.md](real-pc-guide.md). F12 shows the log on screen and S saves it (with what
the NVIDIA driver read) to the stick, for looking at afterwards.
