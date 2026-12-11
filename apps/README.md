# Apps that run separately

Most of Theos's apps are part of the kernel. The ones here are programs of their own: the
kernel's app engine ([`src/user.rs`](../src/user.rs)) runs each in its own address space, at
the processor's lowest privilege (ring 3 on a PC, EL0 on ARM), alongside the desktop on
whichever core is free, and lets it spread work over every core. Such an app can reach
nothing but its own memory and Theos's fonts, which it reads where they are. What it wants
from Theos (the next click, key or frame, its picture shown, sound, a file, more memory) it
asks for by a call, and Theos checks every one; what only some programs may do (the screen,
the microphone, the camera, the person's files, the printers) is refused to any program
without the right. If it goes wrong, whatever way, only it is closed, and all its memory is back at once.

| Path | What it is |
|---|---|
| [`sdk/`](sdk) | `theos-app`, the library an app is built with: the calls into Theos, where a program starts, what a panic does, a heap, work on every core, Theos's own drawing, fonts and maths (the kernel's `gfx.rs`, `font.rs`, `raster.rs` and `math/`, built here), its image decoders and codecs (`image.rs`, `imgfmt/`, `media/`, `video/`), and stand-ins with the kernel's names for its clock, ticks, shared work, sound, keyboard layouts and clipboard (so a built-in app's source builds here as it is) |
| [`calculator/`](calculator) | The Calculator: `calculator.rs` as it was written for inside the kernel, and a few lines round it |
| [`games/`](games) | The games (Mines, Solitaire, FreeCell, Sudoku, Neon Grill, Starbase Breach): `games/` as they were written for inside the kernel, the kernel's 3D core (`src/g3d`), and `main.rs`, which runs the one game each window is started for and keeps the best scores in `Games.txt` |
| [`studio/`](studio) | The Recording Studio: `studio.rs` and `studiorec.rs` as they were written for inside the kernel, with the screen, the sound, the camera and saving reached through Theos's calls (it's the only program with the rights to them); the kernel's video encoders (`src/video`) and text box (`src/textfield.rs`) built in |
| [`tools/`](tools) | The everyday tools, one program started for one of them in each window: Experiments and Show me how (the kernel's `lab.rs`, `sim/`, `g3d/` and `guide.rs`, built in), Mail, the Camera and the Voice Recorder (moved here), the Clock, the Calendar, Notes and Contacts (the kernel's files, which the desktop still reads their files with), with Theos's calls doing what the desktop used to do for them (files, a photo kept in Photos, pointing at something, reading aloud, ringing, Undo) |
| [`docs/`](docs) | The document and reading apps, one program started for one of them in each window: Writer, PDF, the Text Editor, Paint, Spreadsheets, Books and the Encyclopedia (moved here), with the kernel's shared document shell, document formats (`src/doc`), PDF (`src/pdf`), spelling and printing's papers built in; printing, opening files sent from Files and the search, the window's title and where each book was left through Theos's calls |
| [`models/`](models) | The 3D Viewer and the 3D Editor, one program started for one of them in each window (moved here as they were; the kernel's `g3d/` built in): the Viewer's models drawn by the graphics chip's render engine through Theos where it can, every move and button passed to the Editor as they are (Blender's three buttons, G, R and S following the pointer), Edit handing the Viewer's solid or model to the Editor, the Editor's saves seen by the Viewer |
| [`media/`](media) | Music, the Sound Editor, the Video Editor, Photos and Videos, one program started for one of them in each window (moved here, Photos with its editor and print dialog; `src/movie.rs`'s media files' helpers, `src/photos.rs`, `src/videoplane.rs`, `edit.rs` and `retouch.rs` built in), Photos' edits saved with the original kept, the Recycle bin, the desktop picture, playing as Music's, Videos' and the editors' own players, keeping the computer awake while playing, the media keys, a song opened in the Sound Editor, videos saved a piece at a time; Videos' pictures handed to Theos (the overlay plane, or converted on every core), full screen, and H.264 through the graphics chip's video engine where Theos has it |
| `app.ld` | Where a program sits in its own address space (from 4 MiB: code, then what it only reads, then what it writes) |
| `x86_64-theos-app.json` | The build target for PC apps: bare-metal x86-64 like the kernel's, but for an app's place in memory (ARM apps use Rust's own `aarch64-unknown-none`) |

The agreement between an app and the kernel (sixty-two calls, seventeen events, the little
format file requests are written in, and where an app's memory is) is one file,
[`src/appabi.rs`](../src/appabi.rs), which both sides compile.

Nothing here is built by hand: the kernel's `build.rs` builds this directory for the same
kind of computer and the kernel keeps the programs inside its own file, so there is still
one file to start. To build an app alone, from this directory: `cargo build --release`.

How the layer works, what was tried and what isn't done yet:
[docs/hardware.md](../docs/hardware.md), "The app engine". Writing an app or
adding a call: [docs/development.md](../docs/development.md).
