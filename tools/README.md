# tools: building, disk images and tests

Scripts for building the USB image and helpers for testing Solon's code on an ordinary
computer. The Rust tools are separate crates, built for the computer you work on (for example
`cargo build --release --target aarch64-unknown-linux-gnu` on a Raspberry Pi).

| Tool | What it does |
|---|---|
| `make-usb.sh`, `make-usb.ps1` | Build the real-PC USB files (`dist/solon-usb/`) and disk image (`dist/solon.img`): loaders for 64-bit UEFI (behind shim, for Secure Boot), 32-bit UEFI and old BIOS PCs |
| `publish-usb.sh` | Upload `dist/` to the GitHub release `latest` (run by the pre-push hook); the disk image goes up xz-compressed as `solon.img.xz` |
| `update-stick.sh` | Put the new Solon on a plugged-in Solon stick: only its kernel, the user's files untouched, the stick's log kept, unmounted afterwards (run by the pre-push hook; Linux) |
| `make-esp.sh`, `make-esp.ps1` | Assemble the boot folder for QEMU (`esp/`) with the kernel, test photos and (optionally) songs |
| `make-samples.ps1` | Generate the synthetic test photos in `samples/` |
| `secureboot.ps1` | Give Limine the ".sbat" section shim needs for Secure Boot, and test it (see `secureboot/`) |
| `get-bt-firmware.sh` | Download the Bluetooth firmware Intel's and Realtek's adapters need (from linux-firmware, with its licences and a list of its links), once, for the USB image's "firmware" folder |
| `get-voice.sh` | Download the natural voice the USB image carries (Piper's Kathleen) and store it at half precision |
| `get-demo-books.sh` | Download the ten public-domain e-books (EPUB, from Standard Ebooks) the USB image carries for Books, once, with their credits; `--kids`: fifteen children's classics instead (for a "Children's books" folder) |
| `get-steamboat-willie.sh` | Download Steamboat Willie (1928) and copy it onto a Solon stick, for testing Videos |
| `make-demo-music.sh` | Make the seven public-domain demo songs the USB image carries for Music (downloaded once from Wikimedia Commons, checked, turned into MP3, M4A, Ogg, Opus and FLAC with tags and a cover) |
| `mkimg/` | Disk images: the USB image, FAT/exFAT/GPT test disks, CD/DVD images (ISO 9660 + Joliet), partition checks, print-job and file extraction, crash-address lookup |
| `mediatest/` | The players' decoders against FFmpeg, frame by frame and sample by sample; song tags; decoding speed |
| `videotest/` | The Video Editor's H.264 encoder and decoder, AAC, FLAC, MP4 and AVI code against Windows' own codecs |
| `pdftest/` | Renders PDFs with Solon's PDF reader to PNG files |
| `doctest/` | The spreadsheet engine: formulas, number formats, dates, .xlsx and .csv round trips |
| `printtest/` | Each printer language, encoded and decoded again, checking every pixel survives |
| `spell/` | Builds the spelling dictionary from SCOWL's word lists |
| `hidtest/` | The USB input parser (`src/hid.rs`) against descriptors of tablets, mice, media keys, gamepads, keyboards and an Xbox 360 controller |
| `g3dtest/` | The 3D graphics core (`src/g3d`) against Vulkan's rules: which pixels a triangle covers (top-left rule, shared edges, clipped slivers), facing and culling, depth, clipping, perspective-correct interpolation, blending, one core against several, the STL and OBJ readers; lines and points; the editor's meshes (every solid closed and facing out, extrude, subdivide, merge, delete, flip, OBJ and STL there and back). `g3dtest picture.ppm` also draws a scene and times it |
| `bttest/` | The Bluetooth stack (`src/bt.rs`, `btle.rs`, `btfw.rs`) against pretend adapters and devices: search, pairing with a passkey, the HID channels, reconnecting; Low Energy pairing (AES, c1 and s1 against the specification's examples), GATT and reconnecting; Intel and Realtek firmware loads; Bluetooth sound against a pretend speaker (`bta2dp.rs`), and `bttest sbc` to check the SBC encoder (`sbc.rs`) with FFmpeg |
| `cdtest/` | The audio CD reader (`src/fs/audiocd.rs`) with a pretend disc: every sample compared, CD-Text read, WAV files for ffprobe; `cdtest ntfs|ext4|hfs <image> [folder]` reads a whole NTFS, ext2/3/4 or HFS+ volume and compares every file with the folder it was made from; `cdtest bitlocker <folder>` opens each of cryptsetup's BitLocker test volumes every way it can and checks the decrypted volume's SHA-256; `cdtest recover <card or drive image> <list>` runs the deleted-photo search (FAT, exFAT and NTFS) and checks what it finds against the originals' CRC-32s (and `cdtest rawlen <files>` what it makes of each raw camera file); `cdtest ext4write|hfswrite <image> <folder> <out image>` has Solon's writer copy a folder onto an ext2/3/4 or HFS+ volume (into "Copied by Solon", or with `TARGET=<folder>` into a folder that's there, such as a big indexed one; files over 100 KB a megabyte at a time, and one big file given up part way), reads every file back and writes the result for `e2fsck -fn` or `fsck.hfsplus -fn` |
| `hfs-tables/` | `make.py` makes `src/fs/hfs_tables.rs`: Apple's case-folding table from Technote 1150 (the order of names in a Mac's catalog) and Unicode 3.2's decompositions and compositions (how a Mac stores accented names), from Python's own Unicode 3.2 data |
| `speechtest/` | Solon's reading-aloud voices (`src/speech`) on the host PC: text to a WAV file and its sounds (`--sounds`); with `--neural voice.onnx` in the natural voice, `--ipa` shows the natural voice's phonemes, `--vits voice.onnx out.f32 "[ids]" 0 1 0` runs the model on phoneme numbers to compare with Piper's own engine; `mklexicon.sh` makes the pronouncing dictionary; `check.py` has an offline speech recogniser (Vosk) write down 40 test sentences as a measure of how understandable it is, `hear.py` does the same for one WAV (QEMU's `--sound` capture too), `spectro.py` draws a spectrogram |
| `raidtest/` | RAID volumes (`src/raid.rs`) against arrays made by Linux's mdadm: `vm.py setup` downloads Debian's cloud image and installs mdadm in a 64-bit ARM virtual machine (fast with KVM on a Raspberry Pi), `mkarrays.py imsm` and `mkarrays.py md` make Intel Rapid Storage and Linux RAID test disks with files of known CRC-32s, `run.py` boots Solon in QEMU with them (`--drop` leaves a disk out, `--write --copy` sets up Solon storage on a RAID volume and writes to it) and compares every file, and `verify.py` has Linux check what Solon wrote (the Intel metadata's dirty mark, md's check of the copies, the file systems) |
| `zimtest/` | Checks the Encyclopedia's ZIM reader and xz decoder against real Kiwix files on the host PC (`src/zim.rs`, `src/xz.rs`) |
| `mailtest/` | Runs the Mail app's email parser (`src/mail.rs`) over `.eml` and `.mbox` files and prints what it made of each message (sender, subject, date, body preview, attachments with CRC-32s), for checking against the originals; generate test mail with Python's `email` library |
| `acpitest/` | Runs the battery and laptop code (`src/battery.rs`, `src/laptop.rs`: lid, brightness, I2C touch devices; and the vendored ACPI interpreter) against laptops' ACPI tables with a pretend embedded controller; `fetch.sh` gets tables from the linuxhw/ACPI collection, `tests/basics` is a machine with known answers, `tests/qemu/battery.aml` gives QEMU a battery and `laptop.aml` a lid (a wake-up source) and screen brightness (`./run.sh <folders>`, needs nightly Rust) |

See [docs/development.md](../docs/development.md) for how they fit together.
