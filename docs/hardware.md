# Processor and motherboard

Theos's drivers for the processor and the motherboard come a step at a time, starting with
the first PC Theos was tried on: an AMD Ryzen 7 5800X (Zen 3, 8 cores and 16 threads) on an
ASUS ROG STRIX B550-F GAMING WIFI II.

What that board had working already: USB (both of its xHCI controllers), SATA and NVMe. Its
sound was found but silent on the first try (see stage 5).

Theos has no network on purpose (no internet, nothing to download: see the README), so the
board's Ethernet and Wi-Fi stay unused.

## Stages

1. **Know and measure (done).** Settings > This PC, and the log at start:
   - the processor from CPUID: its name, family and model, cores and threads, and (AMD)
     the P-state clocks (MSRs 0xC0010064 and up: FID / DID x 200 MHz);
   - on AMD Ryzen and EPYC (family 17h and newer), the way Linux's k10temp reads them: the
     control temperature Tctl (SMN 0x59800) and each chiplet's (SMN 0x59800 + 0x154 on Zen 3
     desktop parts), through the root complex's SMN index/data pair (PCI 00:00.0, registers
     0x60 and 0x64); package power from the energy counter (MSR 0xC001029B, units in MSR
     0xC0010299); the clock while busy from APERF/MPERF;
   - the motherboard, BIOS and memory modules from SMBIOS (types 0, 1, 2, 4 and 17; serial
     numbers are left alone);
   - the board's sensor chip, Nuvoton NCT6798D or NCT6799D (Linux's nct6775 driver has the
     register map): found once through the Super I/O ports (0x2e/0x4e), then only read:
     temperatures (each channel's source: SYSTIN, CPUTIN, AUXTINx, and the processor over
     SB-TSI), the 7 fan headers' RPM, and the voltages that don't depend on the board's
     resistors (CPU core, 3.3 V, 3.3 V standby, battery). Fan control stays with the board.

   Model-specific registers are read with a probe that turns "not on this processor" (a
   general-protection fault on RDMSR) into "no reading", so other machines and emulators
   simply show less.

   First try on the PC (build ac00e8e): the processor, board, BIOS 3607 and both Corsair
   16 GB DDR4-3600 modules came out right, the chip was found at 0x2e (monitor at 0x290),
   fans read 600 to 1,500 RPM, the board 22 degrees, the processor 41 degrees at 4.85 GHz
   and 51 W while starting up. Two fixes followed: chiplet temperatures past the last
   chiplet are no longer read (k10temp's limit: 8 on Zen 3 desktop; the 5800X has one, and
   registers 11 and 14 read -46 degrees), and the AUXTIN inputs are left out (two read 96
   and 83 degrees: not connected). On ASUS boards the fan headers get names (CPU fan on
   header 2, as on ASUS's other NCT6798D boards), and on the ROG STRIX B550-F the core
   voltage is doubled back (the board halves it) and +5 V and +12 V are read through the
   board's dividers (LibreHardwareMonitor's table for this board).

2. **All the cores (started).** Theos starts the other cores itself (INIT and STARTUP, their
   APIC IDs from the ACPI MADT; on ARM its boot loader starts them through PSCI), or takes
   over the ones a boot loader started (Limine, on older sticks); Theos takes each over (its own GDT, TSS and double-fault stack, the IDT every core shares, interrupts
   off) and parks it in MONITOR/MWAIT on a job counter. `smp::run(n, f)` spreads `f(0..n)`
   over every core, the caller's included, and returns when all are done. Only
   self-contained work goes to the other cores (decoding, scaling); drivers, disks, the
   screen and input stay on the first core, which also takes every interrupt. Used so far
   for photo thumbnails (read one at a time on the first core, then decoded together, in
   groups whose pictures fit in about 512 MB) and the smooth scaling of the screen (the
   second monitor when mirrored, lower resolutions). A processor without MONITOR/MWAIT wakes
   its waiting cores with an interrupt instead (since 2026-12-03, see "More processors and
   motherboards" below); boot option "onecore" puts the other cores to sleep. A benchmark at start logs the
   speed-up (QEMU with 4 cores: 80 ms on one core, 20 ms on four; the sample photos load in
   5.3 s instead of 7.2 s, the slowest single photo being the limit).
   Third step (build after 2026-11-25): several jobs can share the cores at once (four job
   slots instead of one lock, so a background task's job and the desktop's never wait for each
   other), and long background tasks get a core of their own (`smp::spawn`, sleeping in
   MONITOR/MWAIT on their own word with `sleep_on`). A playing video's pictures are decoded
   that way: the PC's log showed VP9 taking 25 ms of every 41 ms frame on the first core,
   between mouse moves and sound top-ups, which is where the mouse lag and the late sound came
   from; now the first core only reads the file and shows finished pictures. Neon Grill's
   table artwork (a few seconds of painting when the game opens) is made that way too; with
   no core free it's painted on the first one, as before.
   Fourth step (2026-12-09): a VP9 picture's tile columns each on a core. The Latitude
   E6530's log showed a 1296x1080 film (24 pictures a second) getting 19 to 24 from the one
   core that decoded it, 32 to 47 ms a picture: it stuttered. Such a picture is four
   columns of superblocks, and nothing in one column depends on another: the contexts, the
   motion vectors looked at and the pixels predicted from all stay inside it. So each
   column gets a decoder of its own (`media/vp9`: `lend`, `decode_tile_row`) that holds the
   same picture, context rows and references as the main one (`Sv`: one vector, several
   holders, each writing only its own columns' places) and they run a row of superblocks at
   a time through `smp::run`. The smoothing filter crosses the columns' edges, so it stays
   one job, but a finished row is filtered while the next is decoded: the next row is
   predicted from the kept unfiltered line, not from the picture, so the two don't touch
   the same pixels. What the columns counted (for pictures whose probabilities adapt) is
   added up at the end. Checked bit for bit against FFmpeg with one thread and with four:
   the film's first 431 pictures, 720p and 1080p clips, 10 and 12-bit ones, and a clip
   made to adapt its probabilities (`-frame-parallel 0`). On a Raspberry Pi 4 (as a
   program, `tools/mediatest speed`): the film 9.1 pictures a second on one core, 22.9 on
   four; 720p 28.7 and 56.8; 1080p 14.2 and 21.6 (four cores there share one memory bus, so
   it isn't four times). Not yet measured on the laptop. Pictures with one tile column
   (small ones) are decoded as before.

3. **The floating-point and vector unit (done).** The kernel was built for Rust's
   `x86_64-unknown-none`, which leaves the unit off and does every float operation in software
   (each one a library call of tens of cycles): MP3, AAC, Vorbis and Opus decoding, fonts and
   PDF drawing all paid for it. Theos now has its own target (`x86_64-theos.json`, SSE2 on),
   and the standard library's core is built for it from source. Every core switches the unit
   on before running any compiled code (`kmain` and `ap_entry` are small assembly entries that
   set CR0.MP, clear CR0.EM/TS, set CR4.OSFXSR/OSXMMEXCPT and line the stack up to 16 bytes),
   then `cpu::enable_simd` turns on XSAVE and AVX/AVX2 where the processor has them (CR4.OSXSAVE,
   XCR0 x87|SSE|AVX), shown in Settings > This PC. Interrupt handlers save the vector registers
   they use (the x86-interrupt calling convention does it with SSE on). There are no processes,
   so nothing else needs saving.

4. **Memory (done).** The heap was the largest usable RAM region capped at 2 GiB; it's now
   the whole region (about 30 GB on the 32 GB PC). Blocks up to 4 KiB, most of what Rust code
   asks for, come from free lists of 28 sizes carved from 64 KiB pieces, each size with its own
   lock, so taking or freeing one is a few instructions and cores rarely wait for each other;
   bigger ones (pictures, sound, files) still come from the first-fit list. Settings > This PC
   shows the size and what's in use.

5. **Sound (works).** The board's Realtek codec (10ec:1168, the ALC1220 that
   ASUS calls SupremeFX S1220A) behind AMD's HD Audio controller (1022:1487) was found and
   set up, and Steamboat Willie's sound was sent to all four of its outputs, but nothing could
   be heard. AMD's controller reads memory without snooping the processor's caches unless told
   to (Linux's hda_intel sets bits 2:0 of PCI register 0x42 to 2 on these), so it most likely
   played stale, silent memory while the picture ran. Theos now sets that, and writes the sound
   ring back from the caches after each write (CLFLUSH) on any controller. Each jack is named by
   its colour and place from the pin's configuration, pin sense says whether something is
   plugged in, and Settings > Sound chooses where sound plays (Automatic follows the jacks
   every second). The RTX 3080's sound function plays to the monitors over DisplayPort (see
   docs/graphics.md, stage 4c).
   Second try: sound plays (Steamboat Willie through speakers on the green jack). At start the
   jacks hadn't said yet that something was plugged in, so Automatic picked the monitor's
   speakers; jacks whose pin asks for it ("trigger required") are now told to look before
   being read, as Linux's read_pin_sense does. Settings > Sound shows only what's connected.
   USB sound devices (USB Audio Class 1 and 2) play too, through a new isochronous endpoint
   in the xHCI driver (`usbaudio.rs`): checked with QEMU's USB sound device.

6. **Smaller things.** Four of the chipset controller's USB 3 ports report a connection but
   never finish link training (front-panel cabling, probably); Theos gives up on them after a
   warm reset each, which costs boot time. The board's RGB lights (an ASUS Aura USB device).

## Theos's own boot loader (2026-12-11)

Theos no longer needs Limine: its own boot loader ([`loader/`](../loader/README.md)) starts it
on 64-bit and 32-bit UEFI, the old BIOS (from the MBR, with VESA modes and the monitor's EDID)
and the Raspberry Pi 4 (dropping from the firmware's EL2 to EL1, the cores through PSCI). On a
PC the kernel starts its other cores itself, from the ACPI MADT, with the same INIT and
STARTUP it uses after deep sleep. With Secure Boot on, the loader starts only a kernel signed
with its key ([secureboot/README.md](../secureboot/README.md)). Tested in QEMU (OVMF, IA32
OVMF, OVMF with Microsoft's keys, SeaBIOS, AAVMF under KVM and emulated at EL2); not yet on
real hardware, where the first thing to check is the log's `smp:` line (all the cores
started) and that the boot photos and the stick are found.

## Network cards, for the local network (2026-12-05)

The local network (printers and scanners in the house; never the internet: see
[network.md](network.md)) runs on a wired card. Two drivers, both polled, neither started
until the network is switched on in Printers:

- **Intel** (`e1000.rs`): the legacy descriptor rings every generation takes. The plain
  cards (8254x; 82571 to 82574, 82583) are reset first; the ones built into Intel chipsets
  (82567, 82577/8/9, I217, I218, I219) are not, because the firmware has already set up
  their separate PHY chip and a reset would need the chipset's own sequence to bring it
  back: their rings are simply pointed at Theos's memory. The address is read from the
  card's first address register, or its EEPROM. Checked in QEMU as 82540EM and 82574L.
  On the E6530 (2026-12-06 log) the 82579LM started and saw the cable at 1000 Mbit/s, but no
  address came from the router, so the PCIe cards now tell the management engine a driver
  has them (CTRL_EXT.DRV_LOAD), turn off the extended receive descriptors, receive-side
  scaling and checksum offloads firmware may leave on, log the firmware and management
  registers, and say what they counted (good, missed and no-buffer frames, ring heads and
  tails) when no DHCP server answers; DHCP is asked six times over about 30 s before a
  link-local address is taken. *The next log says which it was.*
- **Realtek** (`rtl8169.rs`): RTL8111/8168/8169/810x, and RTL8125 (2.5 Gbit), which keeps
  its interrupt mask and transmit poll at other places. *Written from the register
  descriptions, not yet run on a card*: the log line `net: Realtek card started ...` shows
  its status and command registers after starting.

Every network card found is named in the log (`net: ...`), with whether Theos can use it.

**Wi-Fi: Intel Centrino Advanced-N 6205** (`iwl.rs`; 8086:0082/0085, the E6530's), and the
6200 (aerials B and C only) and Ultimate-N 6300 (8086:422B/422C/4238/4239), as Linux's iwlwifi
drives them ("DVM"). Firmware from linux-firmware (`intel/iwlwifi/iwlwifi-6000g2a-6.ucode`,
`iwlwifi-6000-4.ucode` for the older two; both of Intel's file layouts are read) in the
stick's `firmware` folder. The start: the chip claimed from the management engine, its clocks
and power, its memory read (OTP or EEPROM: address, aerials, radio type, crystal and
temperature calibration, the channels allowed here); the firmware's init image loaded
through the service DMA channel, told there's no WiMAX, given the crystal's calibration,
asked to calibrate the radio, its results kept; the chip reset and the runtime image loaded
and given them, the aerials, the radio settings (RXON), the broadcast station and its rates,
the transmit power, the temperature limits (stop at 114 °C, start again at 95) and "always
awake". Then: tuning (RXON per channel, hearing everything while looking round), joining an
access point (the station added with a rate table from 24 Mbit/s down to 6, or to 1 on 2.4
GHz), associated (RXON_TIMING, then RXON with the association ID), frames out on the
best-effort queue with the scheduler's byte counts, frames in with their signal strength.
Decryption stays off in the chip: Theos's own station encrypts and decrypts. The radio
switch (the E6530's slider, or Fn and the aerial key) is read before starting and named
when it's off; the firmware's error table is logged if it stops. *Written without the chip,
from Linux's driver: waiting for the E6530's log.* Its relations that share aerials with
Bluetooth (6230, 1030, 2200, 2230) and the 6250 aren't driven yet.

## Fake USB sticks and cards; deleted photos in a Windows drive's empty space (2026-12-05)

**Check real size** (Disks). A fake stick's controller is set to answer with a size its
flash doesn't have. What's written past the real end is thrown away (most fakes), or the top
of the position is ignored so that it lands on top of the drive's own beginning. `drivecheck.rs`
finds both without filling the drive:

- Only FAT16, FAT32 and exFAT volumes, and only clusters the FAT or exFAT's bitmap says are
  free: up to 256 of them spread evenly over the volume, and its last free one. (The FAT or
  bitmap is read a little at a time: a 2 TB exFAT's is megabytes.)
- Each place's contents are read and kept; a test mark (the place's own position, a number
  made up for this check, filler that follows from both) is written at each, 16 KB at most;
  all are read back; then written again in the opposite order and read back again. A drive
  that answers from a memory of its last writes would have to remember more than half of
  everything written (up to 4 MB) to pass both times.
- For up to 25 of the places that kept their marks, the block found by flipping one bit of
  the position (from the megabyte bit up) is read: on a drive that ignores the top of a
  position the mark is there as well, and the lowest such bit is where it wraps round.
- Everything is written back and read once more. On a drive that wraps round the marks
  landed on real files; what was read through the same wrap is what goes back.
- Marks lost from some point to the end: a fake, and a second round of 256 places between the
  last kept and the first lost finds the end more exactly. Lost here and there: worn. None
  kept, or every write refused: dead, or write-protected.
- While it runs nothing else may write to the drive (Copy to, Backup and Erase refuse it), and
  shutting down or deep sleep ends it with everything put back.
- "Set it up at its real size" erases the drive with one exFAT partition that stops 2% (4 MB
  at least) short of where it really ends.

Checked with `tools/cdtest drivecheck` (thirty pretend drives; see features.md) and in QEMU
with `tools/fakedrive.py`, which serves an image the way a fake would. What it can't see: a
fake that remembers more recent writes than the check makes, and one that wraps round at a
size that isn't a power of two and misses every place tried. Filling the drive is the only
certain test.

**Deleted photos on NTFS, by searching.** After the file table has been gone through, an
NTFS drive's free clusters (its $Bitmap) are now searched for the starts of photos and videos
like a card's. On a 200 MB volume made by ntfs-3g, ten photos and videos deleted and eighty
small files written since (which took their file-table records): the file table alone gives
none of them back; searching brings back 8, byte for byte (the first two were written over by
the folder's index growing). Deleted only: all ten from the file table, with their names, as
before.

**Free space on Windows drives.** Disks said "0 bytes free" for every NTFS volume. It's now
counted from $Bitmap (a megabyte at a time, once per drive: Theos never writes there; a
bitmap over 32 MB, a drive past a terabyte or so, isn't read just for this and shows no
figure). On four volumes made by ntfs-3g the count is to the byte what Linux's `df` says.

*Waiting for a try*: a real fake stick or card (they are easy to find for sale, and the check
has only met pretend ones).

## Writing to Linux and Mac drives; cards in card readers; photos in pieces (2026-12-04)

What the storage round left undone: Linux and Mac drives were only read, a card in a USB
card reader couldn't be written to, and the photo search missed files stored in pieces and
cameras' raw photos.

- **ext2/3/4 written** (`fs/ext4w.rs`): files and folders added, never anything changed or
  deleted. Only on a volume Linux put away clean, with no journal to replay and nothing Theos
  can't keep right (quotas, bigalloc, encryption, case-folding, block sizes over 32 KiB...);
  it's marked not clean while Theos writes. Bitmaps and free counts in each group and the
  superblock; groups never used ("uninit") get their bitmaps made as the kernel would; with
  metadata_csum every checksum (inode, bitmaps, group descriptor, folder blocks and their
  tail, extent blocks, index blocks, superblock), with gdt_csum the old CRC-16. Data in as
  few runs as the free space allows (extents of up to 32,768 blocks, a leaf block past four;
  ext2/3 block maps up to triple indirect). Names go into the folder's first block with
  room or a new block at its end; in an indexed folder (htree: legacy, half-MD4 or TEA hash,
  signed or unsigned) into the block the index picks, which is split by hash when full as
  Linux's `do_split` does, the index block itself split or a second level added when it
  fills. Where a name will go, and the blocks it needs, are checked before anything is
  taken, so a refusal changes nothing. Big files go a piece at a time (Backup): their
  blocks are taken first and the name added at the end; one given up gets its blocks back.
- **HFS+ written** (`fs/hfsw.rs`): a file is a catalog record under its folder and name plus
  a thread record under its own number, inserted into the catalog B-tree in order; full
  nodes are split (the parent's key fixed when a node's first key changes, sibling links
  kept, a new root when the root splits) and the catalog file grows by its clump size when
  it runs out of nodes. Data in at most eight pieces from the allocation bitmap; the
  folder's item and subfolder counts, the volume's file and folder counts, next number and
  free blocks, and both copies of the volume header (the second 1 KiB before the end).
  Names are decomposed by Unicode 3.2's rules (as macOS has since 10.3; Hangul by formula)
  and ordered by Apple's case-folding table from Technote 1150, or code by code on
  case-sensitive HFSX (`fs/hfs_tables.rs`, made by `tools/hfs-tables/make.py`); the reader now
  uses the same table, and puts decomposed names back together with Unicode's pairs instead
  of a list of common accents. Journaled volumes (nearly all) are written to directly, as
  Linux does, only when the journal is empty, with the volume marked "not unmounted" while
  Theos writes; the last-mounted signature becomes "THEO", which makes macOS start the
  journal afresh rather than replay it. Refused: not put away, locked, Mac OS 9 wrapped
  volumes, a catalog or bitmap in more than eight pieces, file numbers used up once.
- **Files and Backup**: one check, `Usb::can_write`, says which drives take copies (FAT,
  exFAT, and Linux and Mac drives Theos may write to; not discs, internal disks, phones,
  NTFS or BitLocker). Before, Backup listed Linux and Mac drives and failed on them. Backup
  writes big files to Linux and Mac drives a piece at a time, as to exFAT.
- **Cards in card readers written**: the write itself worked, but the SYNCHRONIZE CACHE
  after it was given two seconds, and a card (or QEMU writing to a slow disk) can take
  longer: it now has 30 seconds, as Linux gives every command, and writes 20.
- **BitLocker and the security chip**: a drive Windows opens with the TPM asks for the
  recovery key and says why. The TPM gives the key only when the PC started exactly as it
  did for Windows (the measurements of firmware, boot loader and Secure Boot settings in its
  registers must match); Theos starting instead changes them, so no other system can open
  it, which is the point (a stolen laptop's disk stays closed). Not a gap that can be filled.
- **Photos in pieces, and raw photos** (`recover.rs`): a deleted file whose clusters weren't
  one run is followed on exFAT through its FAT chain (when it kept one) and otherwise
  through the free clusters after its first, and kept only when its own structure says it
  ends where its size says. The search knows Canon CR2 and CR3, Nikon NEF, Sony ARW, Olympus
  ORF, Panasonic RW2, Fuji RAF, Pentax PEF and DNG: a TIFF-shaped file's length is the end of
  its furthest strip, tile or preview, through sub-IFDs, EXIF and maker notes (Canon's
  trailing data block, Panasonic's fixed-size raw data); RAF's from its header. Still not:
  a file in pieces on a formatted card (nothing says where its next piece is).
- **Deleted photos on Windows (NTFS) drives** (`recover.rs`): the Master File Table is read
  through its own pieces (and fixups undone) and every record walked; one marked no longer in
  use, for a photo or video (the long name taken over the short "8.3" twin), is brought back
  when its $DATA runs are whole and every cluster is still free in the volume's $Bitmap, and
  its first bytes fit its name. The drive is only ever read. Finding deleted files on NTFS by
  searching free space (as for a formatted card) isn't done yet; `recover_span` now starts the
  search at the drive's NTFS volume, wherever the partition table puts it.

**Checked** (on the Pi; `tools/cdtest`, the Debian virtual machine of `tools/raidtest`):

- ext: 1,514 files (12 MB; Japanese and accented names, a 5 MB video, a file with holes,
  1,500 files in one folder) copied by Theos onto ext2, ext3, ext4, ext4 with 1 KiB blocks,
  64-bit with meta_bg, and inline data: `e2fsck -fn` finds nothing, the volumes are clean,
  every file reads back. Into folders Linux had indexed (3,000 files; half-MD4 unsigned and
  TEA signed) 300 more: leaf blocks split, `e2fsck` clean, Linux's kernel finds every new
  file by name, adds 200 of its own and deletes some, `e2fsck` clean again. 5,000 files into
  one folder on 1 KiB blocks: the index got its second level and split its index blocks;
  clean, and Linux finds all 5,000. A 6 MB volume filled up: the copy stops with "full",
  Linux's reserved blocks untouched, clean.
- HFS+: the same 1,514 files onto plain, journaled, case-sensitive (HFSX) and 512-byte-block
  volumes: Apple's `fsck_hfs` (hfsprogs 540.1) finds nothing on each, the catalog grew twice.
  Names in Korean, Japanese, Greek, with accents, a ligature, an emoji and a colon: `fsck_hfs`
  is happy with their decomposition and order; Linux's hfsplus driver mounts the volume and
  every file's MD5 matches (it shows the emoji as "??", its own limit), and after it adds 300
  files of its own `fsck_hfs` still finds nothing. A volume with an unfinished journal and
  one not put away are refused; a 4 MB one filled up stops cleanly.
- A file given up part way (3 MB) on each kind: the checkers find no lost space.
- In QEMU (`selftest=copyto`): an ext4, an ext2, an HFS+ (journaled) and an exFAT USB drive
  each took a folder, four files and a 3.2 MB file a megabyte at a time through the same code
  as Files and Backup; all read back, and `e2fsck`, `fsck_hfs` and `fsck.exfat` found nothing
  afterwards. A FAT32 card put into a card reader's slot took the same files (it failed
  before the flush fix).
- Photos: the nine test cards (FAT32 in three pieces, exFAT in five and three, raw photos
  deleted and on a formatted card) give back every file byte for byte; in QEMU, Disks'
  "Find deleted photos" on the exFAT card saved the photo in five pieces and the video in
  three into Theos storage, matching their originals.
- Deleted photos on NTFS: an NTFS drive (mkntfs, filled and emptied with ntfs-3g) with 19
  deleted files — seven JPEGs, an MP4, a MOV, a PNG and all nine raw kinds (one in two pieces)
  — gives back every one byte for byte; files still there, and a deleted file whose space a
  new 120 MB file took, are left alone. In QEMU, a partitioned NTFS USB drive (the volume at
  sector 2048): Disks' "Find deleted photos" found the four deleted files from the file table,
  saved them into Theos storage matching their originals (a Linux VM read them back), and the
  drive was unchanged.

## Linux, Mac and BitLocker drives; card readers; deleted photos (2026-12-04)

Four storage things a household runs into (the rest are in storage-plans.md):

- **ext2, ext3 and ext4** (`fs/ext4.rs`; read-only then, written since: above): block groups and their descriptors (32-
  and 64-byte, "meta_bg" placement), inodes of any size, extent trees (ext4, unwritten extents
  read as zeros) and block maps (ext2/3, holes), folders read straight through (the htree
  index isn't needed for that), inline data (small files and folders inside the inode and its
  "system.data" attribute). Dot names and lost+found aren't shown; fscrypt-encrypted files and
  links are left out. The journal isn't replayed (a volume Linux didn't put away is read as it
  is, with a note in the log). Linux's partition types (data and home) are offered on internal
  disks, and a drive formatted with no partition table is found too.
- **HFS+ and HFSX** (`fs/hfsplus.rs`; read-only then, written since: above): the catalog and extents-overflow B-trees
  (TN1150), files in more than eight pieces, HFSX's case-sensitive names, journaled volumes,
  the HFS wrapper of Mac OS 8.1-9 volumes, the Apple Partition Map (`part.rs`, Macs before
  2006), hard links to files (the hidden "HFS+ Private Data" folder) and to folders (Time
  Machine's), decomposed names put back together for the common accented letters. Not read:
  compressed files (decmpfs) and resource forks.
- **BitLocker** (`fs/bitlocker.rs`): as Linux's cryptsetup reads it (lib/bitlk). The FVE
  metadata (three copies, each checked by its CRC-32), the key protectors, AES-CCM to unwrap
  the volume master key and then the full volume key, the recovery key (8 groups of 6 digits,
  each a multiple of 11) and passwords stretched with 1,048,576 rounds of SHA-256, startup key
  files (.BEK), clear keys. Sectors: XTS-AES 128/256, AES-CBC 128/256 with the encrypted-offset
  IV, and AES-CBC with the Elephant diffuser (as dm-crypt undoes it); 512- and 4096-byte
  sectors; the first sectors read from where BitLocker moved them, the metadata's places as
  zeros. AES is Theos's own, with tables (about 80 MB/s on the Pi 4, one core). An unlocked
  volume reads through its key inside the volume's sector access (`VolumeIo`); writing to it is
  refused. Unlocking happens in Files: a locked volume is a drive whose listing says it needs
  its key, and is replaced by what's inside once unlocked.
- **Card readers** (`msc.rs`, `usb.rs`): GET MAX LUN, and each logical unit (slot) its own
  drive, named by what its INQUIRY says it takes. A slot with no card, or a one-slot reader
  plugged in empty (before, such a reader was dropped), is asked with TEST UNIT READY every two
  seconds; a card reader's slot with a card is watched the same way for the card coming out
  (USB sticks aren't: most say they're removable too).
- **Deleted photos** (`recover.rs`, Disks): reads FAT12/16/32 and exFAT itself (free
  clusters from the FAT or exFAT's bitmap; every folder, deleted ones' first cluster too).
  Deleted entries (FAT: 0xE5, their long-name parts kept; exFAT: entry sets with the in-use bit
  clear) are brought back when all their clusters are still free and their first bytes fit
  their name. Then free clusters (every sector when there's no known file system) are searched
  for JPEG, PNG, HEIC, MP4, MOV, 3GP, AVI and BMP starts, followed to their end by their own
  structure; all of a file found must be in free space. On NTFS (Windows drives) it reads the
  Master File Table instead: records no longer in use whose $DATA clusters are still free in
  $Bitmap (free-space searching isn't done there yet). What's found is copied into
  "Photos/<date> Recovered from <drive>" a few megabytes at a time; the drive is never written.

Found on the way: small FAT32 volumes made by Linux (`mkfs.vfat -F 32` on a few hundred
megabytes) have fewer clusters than the cluster-count rule allows FAT32, and were read as
FAT16. Both the FAT reader and the search now go by the boot sector, as Linux and Windows do
(a 16-bit FAT size and root size of 0 mean FAT32).

**Checked** (`tools/cdtest`, on the Pi; volumes made by Linux's own tools, filled in the
Debian virtual machine of `tools/raidtest` where the host has no tool):

- ext: `mke2fs -d` images of a folder with 1,512 files (photos, a 5 MB file, 1,500 small
  files in one folder, deep folders, accented and Japanese names, a file with holes, an empty
  file, hidden dot files): ext2, ext3, ext4, ext4 with 1 KiB blocks, 64-bit with meta_bg, and
  inline data. Every file read whole and in 70,001-byte pieces and compared: all match (on the
  inline-data image `mke2fs` itself stored the file with holes 1,500,160 bytes long, as its own
  `debugfs` shows; Theos reads it as stored).
- HFS+: `mkfs.hfsplus` (hfsprogs) volumes filled by Linux's hfsplus driver with the same
  files plus a hard link and two files written 4 KiB at a time in turns: plain, HFSX, journaled,
  wrapped (Mac OS 9 style) and with 512-byte blocks (the fragmented files' catalog records list
  128 of their 208 and 1,600 blocks; the rest came from the overflow tree). All 1,515 files
  match on each.
- BitLocker: all 21 volumes of cryptsetup's test set (made on Windows 7 to 11, with their
  passwords, recovery keys and the SHA-256 of each whole decrypted volume): 19 open with every
  secret they have (passwords, recovery keys, a second recovery key, startup key files, a clear
  key) and decrypt to exactly cryptsetup's SHA-256; a wrong password opens none; the two that
  cryptsetup doesn't open either (encrypt-on-write, and one mid-conversion) are refused, saying
  why. In QEMU: a BitLocker USB drive shows as locked in Files; typing its recovery key into
  Files' box opens it (a password too, with `selftest=files unlock=...`).
- Card readers in QEMU (a USB card reader with three slots, plugged in after start): an ext4
  card, an empty slot and an old Mac disk (Apple Partition Map, HFS+) found; a card put into the
  empty slot appears in about two seconds and one taken out goes; every file read matches.
- Deleted photos: FAT32, exFAT and FAT16 cards with photos and videos deleted (one partly
  written over by a new photo), a formatted FAT32 card, and one with its first 4 MB wiped: every
  file that was still there came back byte for byte (25 files), nothing that wasn't deleted was
  taken, and an EXIF thumbnail inside a photo wasn't mistaken for a photo. In QEMU, Disks' "Find
  deleted photos" on the first card saved the 5 into Theos storage, each matching its original,
  and the card image was unchanged.

*Waiting for a try* with real drives: a Mac's, a NAS's, a Windows PC with BitLocker, and a
multi-slot card reader.

## RAID volumes (2026-12-04)

Disks that make up a RAID volume used to be left alone (and only Intel's were recognised).
Now `raid.rs` puts the volume back together from the description each of its disks keeps,
whatever mode the controller is in, and the volume is one disk: in Disks, in Files (its
partitions, like any internal disk's other partitions) and for Theos storage.

- **Intel Rapid Storage** (the firmware's "RAID On", and Intel VMD on newer PCs): the
  metadata at the end of each disk ("Intel Raid ISM Cfg Sig.", laid out as Linux's mdadm
  reads it in super-intel.c), checksum checked. Its disks are matched by serial number (ATA
  IDENTIFY words 10-19, or the NVMe serial number; spaces dropped, the last 16 characters
  kept). RAID 0, 1, 5 (left-asymmetric parity) and 10, and two volumes on the same disks
  (Matrix RAID). The copy of the metadata written most recently counts: a disk whose own copy
  is older is out of date and isn't read. On 4096-byte-sector disks Intel's numbers are in the
  disk's own sectors.
- **Linux md**: superblocks 0.90 (at the end of the device), 1.0 (end), 1.1 (start) and 1.2
  (4 KiB in), on whole disks or partitions, checksums checked. Linear, RAID 0 (disks of one
  size), 1, 4, 5 and 6 (every parity layout md uses), and 10 with the "near" layout (mdadm's
  default; "far" and "offset" aren't read). A member whose event count is behind is out of date.
- **A disk missing**: RAID 1 and 10 read from the other copy, and RAID 4, 5 and 6 rebuild the
  missing disk's blocks from the parity (one disk: RAID 6's second parity isn't used). A read
  that fails on one disk is tried the same way. A volume that can't be read (RAID 0 with a
  disk gone, or too many missing) is still listed in Disks, saying why, and its disks are
  named, with their serial numbers when two are the same model.
- **Writing**: only healthy Intel RAID 0, 1 and 10 volumes, so that Theos storage can be set
  up in free space on one. Before the first write to a RAID 1 or 10, Theos marks the volume
  dirty in the metadata on each of its disks (generation one up, new checksum), and clean
  again three seconds after the last write, before turning off or restarting, and before
  sleep. After a power cut in between, Rapid Storage checks the copies against each other, as
  after its own. Everything else is only read, and Disks says why: RAID 5 (Theos doesn't keep
  parity up to date), a volume with a disk missing, being rebuilt or changed by Rapid
  Storage, left dirty by the last system that used it, or keeping a write-intent bitmap; and
  Linux's arrays.
- **Not read**: Intel volumes sped up with Optane memory; AMD's RAIDXpert (its format isn't
  published, and Linux doesn't read it either); RAID cards with their own processor (Broadcom
  MegaRAID, Dell PERC, which need a driver of their own); Windows' software RAID (Storage
  Spaces, dynamic disks). Theos doesn't rebuild a volume onto a new disk: Rapid Storage does
  that, in the firmware's setup or in Windows.

Checked against arrays made by Linux's mdadm 4.2 (Debian 12 in a virtual machine on the Pi,
`tools/raidtest`): Intel RAID 0 (NTFS), 1, 5 and 10, and Matrix RAID (a RAID 0 and a RAID 1 on
two disks) on SATA disks, and RAID 1 on two NVMe drives; and Linux arrays: 0.90 RAID 5 (FAT32),
1.0 RAID 1 (NTFS), and 1.2 RAID 1 on partitions, RAID 0, RAID 5 (left-symmetric, and
left-asymmetric with 128 KiB chunks), RAID 6, RAID 10 and linear (two disks of different
sizes), exFAT unless said. Each holds five files of random data, from 1 KB to 5 MB. Theos read
every file in QEMU, with the disks attached under the serial numbers mdadm saw, and every
CRC-32 matched. With a disk taken away, Intel RAID 1, 5 and 10 and Linux RAID 1, 5, 6 and 10
(for RAID 10, one disk gone from each mirrored pair) still read every file, and RAID 0 is
listed as unreadable. Writing: Theos set up its storage in the free space on an Intel RAID 1 and wrote a
3 MB file. Linux then found the metadata clean (its generation two up: dirty once, clean once),
the two copies identical (md's check: 0 mismatches), both exFAT file systems clean, and the
file's CRC-32 right. With QEMU stopped half a second after the write (a power cut), the
metadata said dirty, as it should. *Waiting for a try on a real PC with Rapid Storage.*

## More processors and motherboards (2026-12-03)

Four things that left whole groups of PCs with less than they could have. None of the
hardware is here to try; each was checked in QEMU as far as it goes there.

**Every core on processors without MONITOR/MWAIT** (`smp.rs`, `interrupts.rs`). The other
cores wait for work in MWAIT, watching a counter. AMD's Bobcat and Jaguar processors (E-350,
Athlon 5350, A4-5000: families 14h and 16h), VIA's, and most virtual machines don't have
those instructions, and there Theos ran on one core. Now such a core halts (`sti; hlt; cli`)
and whoever adds work sends the others an interrupt (vector 0xF0, to "all but me" through the
local APIC). Each waiting core counts itself in `HALTED` first and looks at its word once
more after that, and the sender only sends when the count isn't zero, so a wake-up can't
slip between the look and the halt (the interrupt is taken the moment `sti; hlt` lets it
in). A worker's local APIC is switched on with every local interrupt masked, so that one
vector is all it ever takes. Tasks that sleep on the timer's tick counter (a video being
decoded) are woken by the first core's timer interrupt, only while one of them waits. QEMU's
plain processor with 4 cores: "smp: 3 of 3 more cores ready for work", 8 parts in 20 ms
instead of 90 ms, four photos decoded at once, and deep sleep (S3) and wake with the cores
started again. Processors with MWAIT work as before.

**AMD processors from before Ryzen** (`cpu.rs`): families 10h to 16h, that is Phenom II,
Athlon II, FX, the A-series, E-350, Athlon 5350. Their temperature is in the processor's own
PCI device (00:18.3, register 0xA4: eleven bits in eighths of a degree; with CurTmpTjSel = 3
they count from -49 degrees), on family 15h models 60h to 7Fh (Carrizo, Bristol Ridge) behind
the root device's index and data registers (0xB8/0xBC, index 0xD8200CA4), as Linux's k10temp
reads them. Left alone where k10temp leaves it alone: socket F and AM2+ processors whose
sensor can't be trusted (erratum 319: told by the package type, DDR3 memory and the model).
The P-states give the clock: 100 MHz x (FID + 16) halved DID times (FID + 8 on family 11h).
Also VIA's C7 and Nano and Zhaoxin's processors: whole degrees in a register of their own
(0x1169 or 0x1423, Linux's via-cputemp). QEMU's Phenom, Opteron and Core 2 models start and
use every core; it has none of the sensors, so the readings wait for a real one. (QEMU's
"Opteron_G4" and "Opteron_G5" models hang in the firmware before Theos is loaded; a Phenom
given family 15h starts, so that is the emulator's.)

**Three more families of sensor chip** (`hwmon.rs`), six in all:
- Nuvoton NCT6683D, NCT6686D and NCT6687D (`nct6683`): on most MSI boards since about 2019
  and some ASRock and Intel ones. Not a register bank but a small controller: page, index
  and data ports at base + 4, + 5, + 6. Each of 32 monitor channels says what it measures
  (0x1a0 and up: a thermistor, the processor over PECI or AMD's TSI, the chipset, one of the
  chip's supply voltages) and holds a 16-bit value (0x100 and up); fans are in RPM at 0x140
  and up, those in use marked at 0x1c0. On MSI boards the fans are named CPU, pump and
  system fans (the order MSI wires them); thermistors keep the chip's numbers.
- Nuvoton NCT6775F and NCT6776F (`nct6775`): boards of 2010 to 2012. Temperature channels
  with sources at 0x621, fans as counts at 0x630 (the NCT6775F in 16 bits with a divider at
  0x506/0x507, the NCT6776F in 13 bits), voltages at 0x20 and up.
- Winbond W83627EHF, EHG, DHG, DHG-P, W83667HG and HG-B (`w83627ehf`): boards of 2006 to
  2011. Temperatures at 0x27, 0x150 and 0x250, three fans as 8-bit counts with dividers
  whose bits sit in 0x47, 0x4b and 0x5d.
Boot options `testsensors=msi`, `nct6775`, `nct6776`, `winbond` and `w83667` each add a
pretend chip; all five read as their made-up registers say.

**32-bit UEFI.** Some PCs pair a 64-bit processor with 32-bit firmware: Bay Trail and Cherry
Trail tablets, sticks and mini PCs (Atom Z3735F and its relatives), and the first Intel Macs.
They look for `EFI/BOOT/BOOTIA32.EFI`, which the stick didn't have; now it does (Limine's
32-bit loader, which switches to 64-bit mode and starts the same kernel). There is no signed
shim for it, so Secure Boot must be off on those. Theos asks the firmware for nothing once
it runs, so nothing else differs. Checked with Debian's 32-bit OVMF (`ovmf-ia32`): Theos
starts, two cores. What such a tablet then needs (its eMMC, its touch screen over I2C, sound
over I2S) is another matter: eMMC is read, the rest isn't done.

## Intel processors, and more sensor chips (2026-12-01)

**Intel processors** (`cpu.rs`) now show what AMD's do, read as Linux's coretemp and intel_rapl
read them: the temperature from IA32_PACKAGE_THERM_STATUS (MSR 0x1B1, the hottest core; or
IA32_THERM_STATUS 0x19C, this core, where there's no package sensor), in degrees below TjMax
(MSR_TEMPERATURE_TARGET 0x1A2, bits 23:16; 100 if it can't be read); package power from the
RAPL energy counter (MSR 0x611, its unit in MSR_RAPL_POWER_UNIT 0x606: the same layout as AMD's,
so one piece of code reads both; a counter that never moves, as emulators give, shows nothing);
the base clock from MSR_PLATFORM_INFO (0xCE, bits 15:8, 100 MHz each) and the top boost from
MSR_TURBO_RATIO_LIMIT (0x1AD, bits 7:0), or CPUID leaf 0x16. The clock while busy was already
APERF/MPERF on both.

**Cores and threads** are counted from the cores' APIC IDs, which Limine lists: IDs that differ
only in the thread bits (CPUID leaf 0xB's shift) are one core. Before, Intel's count came from
the first core's threads per core, which made a hybrid processor's efficiency cores (one
thread each) count half. **Hybrid processors** (CPUID 7 EDX bit 15): each core notes its type
as it starts (CPUID leaf 0x1A: 0x40 performance, 0x20 efficiency), and This PC says "8
performance + 8 efficiency cores". Background tasks (a playing video's decoding, `smp::spawn`)
go to a performance core when one is waiting: an efficiency core leaves the task alone while a
performance core is idle.

**Sensor chips** (`hwmon.rs`), each found with its own Super I/O key and ID, read as Linux's
drivers read them:
- the whole Nuvoton NCT6779D to NCT6799D family (`nct6775`; one layout): fans as RPM at
  0x4c0-0x4ce, temperature channels with sources (motherboard, CPU socket, the CPU over PECI;
  the extra channels at 0x670 on the NCT6791D and later), the CPU core voltage at 8.88 mV a
  step (8 mV on the NCT6798D and NCT6799D), 3.3 V, 3.3 V standby and the battery;
- ITE IT86xx and IT87xx (`it87`; key 0x87 0x01 0x55 0x55, or 0xaa at 0x4e; environment
  controller in logical device 4): temperatures 1-3, fans 1-6 as 16-bit counts, the CPU core
  voltage at 16, 12 or 10.9 mV a step by chip;
- Fintek F71808, F71862, F71868, F71869, F71882 and F71889 (`f71882fg`; maker ID 0x1934):
  temperatures 1-3, fans as 16-bit counts, 3.3 V.

ITE's and Fintek's temperature and fan inputs are wired differently on every board, so they're
numbered rather than named. Boot option `testsensors=nuvoton` (or `ite`, `fintek`; more since, see above) adds a pretend
chip whose registers hold a desktop at rest; in QEMU each reads as expected in the log and in
This PC. Not yet tried: Intel's registers on a real processor (QEMU's Intel models don't have
them) and the ITE and Fintek chips.

## Timer and interrupts on legacy-free PCs (2026-12-01)

Theos's 100 Hz timer came from the PIT (8254) through the 8259 PIC, with the keyboard and
mouse on the PIC too, and the local APIC passing the PIC's interrupts on (LINT0 as ExtINT).
Newer PCs can lack those or switch them off (the PIT stopped in low-power states, no 8259s,
"hardware-reduced" ACPI), and Theos then stopped at "The system timer isn't sending
interrupts". Now, where the firmware's MADT lists an I/O APIC (`firmware.rs`, shared with ARM;
`interrupts.rs`):

- **The timer** is the first core's local APIC timer, periodic at 100 Hz (divide by 16). Its
  speed is measured at start: counted down from the top for 20 ms of a reference clock, the
  HPET's main counter (started if the firmware left it stopped), else the ACPI PM timer
  (3.579545 MHz, 24 or 32 bits, from the FADT), else the time-stamp counter's speed from CPUID
  leaf 0x15 (crystal and ratio) or 0x16 (base clock). The same 20 ms gives the time-stamp
  counter's speed, which `cpu::tsc_per_us` then uses. CPUID 6's "always running APIC timer" is
  logged; the first core idles with HLT, which keeps the timer running either way.
- **The keyboard and mouse** (ISA IRQ 1 and 12) go through the I/O APIC to the first core,
  where the MADT's interrupt source overrides say (GSI, polarity, trigger); every other input
  is masked, as the PIC's were. The 8259s are still set to vectors 32-47 (so a stray one is
  caught) and then masked.
- **If the timer doesn't tick** within half a second of interrupts being switched on, Theos
  goes back to the PIT and the 8259 by itself. Boot option `legacytimer` uses them from the
  start; PCs without an I/O APIC or a reference clock always do.
- **Deep sleep**: on waking, the routes and the timer are set again (the I/O APIC forgets).

Checked in QEMU (q35) with `QEMU_EXTRA="-machine pit=off"` (the old way never reaches the
desktop there), `hpet=off` (measured against the ACPI timer), `pic=off,pit=off`, and the boot
option `legacytimer`: the desktop, the PS/2 mouse and stray interrupts (`straytest`) in each;
deep sleep with the PIT off: asleep, awake, the mouse working after.

# Laptops

The first laptop tried (2026-11-26) was a Dell Latitude E6530: Intel Core i7-3740QM (Ivy
Bridge), Intel HD 4000 graphics plus an NVIDIA "NVC1" (Fermi, 10de:0dfc) in Optimus mode,
16 GB, a T-FORCE 256 GB SATA SSD and a DVD drive. Theos started from its stick there (USB,
sound, keyboard, touchpad and the screen worked), but found no internal disk and showed no
battery.

## Bluetooth sound (2026-12-03)

Headphones and speakers (A2DP, Theos as the source), in three parts:

- `sbc.rs`: an SBC encoder (the format every A2DP device must take), as the A2DP
  specification's appendix describes it: 16 blocks of 8 bands a frame, the 80-tap analysis
  window, scale factors, joint stereo per band where the half-sum and half-difference need
  smaller numbers, bits shared out by loudness, CRC-8. Checked on the host: 30 seconds of
  music encoded at 44.1 kHz (bitpool 53, 119-byte frames) and 48 kHz (bitpool 51, 115 bytes)
  and decoded by FFmpeg comes back with gain 1.000, the codec's 73-sample delay, and 58 and
  59 dB signal to noise (44 dB at bitpool 32); `bttest sbc` makes the files.
- `bta2dp.rs`: AVDTP on PSM 25: DISCOVER, GET_CAPABILITIES, SET_CONFIGURATION (48 kHz if the
  device has it, since that's Theos's own rate; else 44.1 kHz, made from 48 kHz by taking
  each new sample between the two nearest old ones), OPEN, a second channel for the sound,
  START and SUSPEND; and the same messages answered when the device leads (one end point, an
  audio source). A device that reconnects, opens the channel and then waits is asked after a
  second. Sound goes as RTP: 12 bytes of header, the count of SBC frames, the frames (as
  many as fit the channel's MTU and the adapter's packet length).
- `bt.rs` opens PSM 25 after pairing a device whose class says audio, accepts it from a known
  one, reads the adapter's buffer size, and counts its room (Number Of Completed Packets):
  with no room a packet of sound is dropped rather than queued, so sound never runs late.
  `usb.rs` lists a set-up device with the USB sound devices (so Settings > Sound and the
  automatic choice treat it the same), takes sound from the queue those play from at the
  pace of the processor's clock, and reports what has been heard by now (150 ms behind what
  was handed over).

`tools/bttest` plays a speaker: pairing ("just works"), Theos leading (48 kHz, bitpool 51),
the speaker leading after reconnecting (44.1 kHz, its bitpool 40), packets and their headers,
an adapter with no room, a speaker that waits, a device with no sink. **Not tried on a real
adapter or speaker**: QEMU has no Bluetooth, and the E6530's adapter has only been seen to
be found so far. Not done: AVRCP (the headphones' buttons and volume), microphones (HFP),
better codecs (AAC, aptX), connecting to a known speaker from Theos's side.

## Idle cores sleep deeply (2026-12-03)

The E6530's log showed 13.6 W for the processor with Theos just started: its cores halted
(HLT, or MWAIT asking for the lightest state, C1) but went no deeper. Intel processors offer
deeper idle states through MWAIT's hint: the clock stopped (C3), then the core's power cut
(C6), and with every core there the whole package powers down. Now, on a real Intel
processor that lists such states (CPUID 5: MWAIT extensions, wake on a masked interrupt, the
sub-state counts in EDX), whose local timer keeps running in them (ARAT) and whose time-stamp
counter doesn't stop, idle cores ask for the deepest state up to C6 (`cpu::deep_idle_hint`:
hint 0x20, or 0x10 where C6 isn't listed): the worker cores in `smp::sleep_on` (a write to
the word they watch wakes them from any depth), and the first core in the main loop
(`cpu::idle`: MONITOR on a word nothing writes, then MWAIT with interrupts still held off and
ECX bit 0 set, so a waiting interrupt ends the sleep at once and is taken when interrupts
are let in again; nothing can slip in between the loop's last look and the sleep). Waking
from C6 takes about a tenth of a millisecond, far below the 10 ms timer.

It's switched on with care, since it can't be tried in QEMU (virtual machines don't offer
these states, and Theos doesn't use them there): Settings.txt notes `deep_idle=1` ("being
tried") before the first use and `2` ("works") a minute later. A start that finds 1 knows
the last one never got that far, writes 3 and leaves the cores halting as before. Turning
the computer off or restarting it from Theos's menu within that minute puts the mark back to
0 (try again). Without Theos storage (nowhere to keep the mark) it isn't tried. Boot option
`nodeepidle` leaves it off. To see what it saves, the log now says once a minute what the
processor drew over that minute (`cpu: ... package 4.2 W`). Not done: AMD processors (their
deeper states are entered through an I/O port the firmware describes, not MWAIT hints).
(Choosing the processor's speed came on 2026-12-09: see below.)

## The processor's speed, and a timer that doesn't tick (2026-12-09)

**Speed** (`src/cpuspeed.rs`). The firmware starts every core at one speed (usually the rated
one: never slower, never boosted) and Theos used to leave it there. Now, on processors whose
time-stamp counter keeps one rate whatever the speed (Theos keeps time by it), by kind:

- **Intel hardware P-states** (HWP: Skylake, 2015, and newer; CPUID 6 EAX bit 7): switched on
  (IA32_PM_ENABLE), each core given its whole range (IA32_HWP_CAPABILITIES' lowest and highest
  into IA32_HWP_REQUEST, no "desired" level: the processor picks) and the energy-performance
  preference Linux calls balance_performance (0x80), or balance_power (0xC0) on the battery.
- **Intel ratios** (Nehalem to Broadwell; not the early Atoms or Core 2): a ratio asked for in
  IA32_PERF_CTL, between MSR_PLATFORM_INFO's lowest and the boost's (MSR_TURBO_RATIO_LIMIT, if
  the firmware didn't switch the boost off; on the battery the rated ratio is the top). The
  first core's choice is made each turn of the main loop, at most every 10 ms, as Linux's
  intel_pstate makes it without HWP: 1.25 x top x the share of the time the core wasn't idle
  (MPERF against the time-stamp counter), and half-way up to the ratio it really ran at
  (APERF/MPERF) if that was higher. A key, a click or the mouse asks for the top at once, for
  a fifth of a second. The worker cores ask for the top once (they sleep when they have no
  work, and a sleeping core has no say: these processors run every core at the fastest speed
  an awake one asks for). At start the lowest ratio and the top are each asked for and the
  speed measured (2 ms of spinning, APERF/MPERF): the log says both.
- **AMD CPPC** (Zen 3, 2020, and newer where CPUID 8000_0008 EBX bit 27 says so): switched on
  per core (MSR C00102B1), the request (C00102B3) from the capabilities (C00102B0): highest,
  the lowest worth using ("lowest nonlinear") as the floor, no desired level, the same
  preference.
- **Older AMD P-states** (family 10h on, with hardware P-state control): the state's index in
  MSR C0010062. The first core: the slowest below a fifth busy, the fastest above three
  fifths, steps between; worker cores the fastest while they work and the slowest before they
  sleep (each core has its own speed; the voltage follows the fastest).

Each core applies the policy itself (these registers are per core): the first in the main
loop, a worker when it next wakes and sees the policy's count changed (charger plugged or
pulled). Registers are first written through `wrmsr_safe` (a refused write leaves things as
they were). Not in a virtual machine. After deep sleep everything is applied again. Boot
option `nospeedcontrol` leaves the firmware's speed. The log: `speed: ...` at start, and once
a minute how the first core's choices went ("% the lowest, % the top"), beside the minute's
measured clock and power. None of it can be tried in QEMU.

**On the Latitude E6530 (i7-3740QM, 2026-12-09)**: ratios 12 to 27 with the boost to 37; the
firmware had asked for 27 on every core (2.7 GHz, never more). Asked for 37, the first core
ran at 3,488 MHz (ratio 35, the boost with several cores awake); the lowest ratio asked for at
start still read 2,691 MHz (other cores were busy starting up, and the fastest request wins).
In use: a minute of light clicking averaged 2,038 to 2,105 MHz while awake (63 to 65% of the
choices the lowest, a quarter the top), a game and a film 3,518 to 3,619 MHz. The other three
kinds haven't run on a real processor yet. To tell what idling costs now, the log also says
each minute how deeply the first core and the package slept (`cpu: this core awake ...`, from
the processor's residency counters).

**Timer** (`interrupts::idle_for`, `Desktop::quiet_ticks`). The main loop used to be woken by a
steady 100 Hz tick. With the local APIC timer (and on ARM the generic timer) the first core,
about to sleep, now asks the desktop how long nothing will need looking at, sets the timer
once for then, and sleeps: one tick while anything is going on that wants every tick without
showing it (sound playing or recording, speech, the network, work in the background, a
video, a recording); three ticks with keyboards, mice or touchpads that have to be asked
(USB, I2C, Bluetooth: nothing interrupts Theos for them); else ten; with the screen asleep
twenty-five (five with a keyboard that's asked). For a second after any key or movement,
and three tenths after anything was drawn, it's one tick regardless, so nothing that's
moving is ever looked after late. A PS/2 key or touchpad interrupt ends the sleep at once.
When it wakes, the steady tick is put back until the next quiet sleep. The count of ticks
everything times itself by (`TICKS`) is no longer counted but read from the time-stamp
counter (ARM: the timer's own counter), so it's right however long the sleep was. Only where
that counter's rate is steady (or in a virtual machine); not with the old PIT. Boot option
`notickless`: a steady tick, counted. Measured in QEMU, a minute with a note open and nothing
happening: 775 timer wake-ups with the PC's PS/2 keyboard and mouse (6,000 before), 2,015 on
the ARM machine with its USB keyboard and mouse. On the E6530's first try the timer never
slept longer than a tick: the local network was on (over Wi-Fi), which counted as "going on".
Now a network that's joined, has its address and has nothing under way (no connection open,
no printer still being asked, the Printers app closed) counts as one more device that has to
be asked (three ticks). The log says each minute
(`timer: woke the processor ... times`). Truly long sleeps wait for interrupts from USB
controllers (message-signalled interrupts), which Theos doesn't use yet.

**Measured on the E6530 on 2026-12-09 (build f737c49; Wi-Fi joined, a USB mouse, four minutes
left alone on mains power)**: 2,123 timer wake-ups a minute where there were 6,000; the speed
chosen was the lowest 95% of the time (1,217 MHz while awake); the first core was awake 2.9%
of the time and in its deepest sleep (C6) 96.3%; the whole package was in C6 73.4% of the
time and in C2 22.8%; and the package drew 5.1 W. The graphics chip's standby is allowed by
that laptop's firmware (RC6 and its deeper kind), and since Theos lets go of the chip between
jobs the package does reach its deep sleep. (That log's line about the graphics' standby
always found the chip awake, because reading it woke the chip: it now reads the chip's
counter of time spent in standby, without waking it.) While a film played with the timer
ticking steadily, the package drew 17 to 18 W.

## Disk health (2026-12-03)

`InternalDisk::health` asks a disk for its own report, at most every ten minutes: on SATA and
IDE disks SMART (command B0 with the sub-command in the feature register and 4F C2 as its
password: D8 switches reporting on, D0 reads the 512-byte attribute table, DA asks for the
verdict, which comes back as the password unchanged or as F4 2C when an attribute has passed
its threshold; on AHCI that answer is read from the register FIS in the port's receive
area), on NVMe the health log (page 2). Kept from SMART: reallocated sectors (5), hours (9),
temperature (194, else 190), pending and uncorrectable sectors (197, 198), and for SSDs the
life left as attribute 231, 233, 177 or 202 gives it (shown, never a reason to warn by
itself, since makers number it differently). From NVMe: the warning bits, spare against its
threshold, percentage used, temperature, hours, media errors. A disk is "worrying" when it
says so itself, has unreadable sectors, or has replaced a hundred or more. Disks shows the
line under each internal disk (red when worrying); the desktop asks 20 seconds after start
and hourly, and shows one notice per start. Boot option `testhealth` makes every disk say
it is failing. In QEMU: its SATA and IDE disks answer "good, 31 °C, 1 hour", its NVMe
drive "good, 50 °C, 0% of its life used". USB drives aren't asked.

## Windows drives: NTFS, read-only (2026-12-03)

`fs/ntfs.rs` reads NTFS volumes: USB drives, SD cards and the partitions of internal disks.
Everything is a record in the Master File Table; the reader follows the boot sector to the
MFT's own record (its runs say where the rest of the MFT is), undoes each record's fixups
(the last two bytes of every 512 are swapped for a check value when written), and finds a
file's data in its unnamed DATA attribute: inside the record for small files, as runs of
clusters otherwise, the pieces of a very scattered file gathered from the other records its
attribute list names. Holes read as zeros, as does what lies past the "initialized" length.
Files compressed by NTFS (LZNT1, 16 clusters at a time) are unpacked a piece at a time. A
folder is its INDEX_ROOT plus, for big folders, every index block its bitmap marks as in
use. Not listed: the system files (records below 16), short 8.3 names, entries that are both
hidden and system (System Volume Information, $RECYCLE.BIN, pagefile.sys), folders that are
links to others (reparse points), encrypted files. Times are stored in UTC and shown as they
are. Nothing is ever written: the volume can't be a backup or copy target.

`part.rs` also follows an MBR disk's extended partition now (types 05, 0F, 85): each table
in the chain names one logical drive and the next table.

**The disk inside the PC.** At start, each internal disk's other partitions that hold
someone's files are mounted and offered to read from, like a USB drive that's always there
(`Storage::init`, `Usb::add_internal`, `Media::Internal`): on a GPT disk the "basic data"
partitions, on an MBR disk every partition that mounts; not the firmware's own (a small FAT
volume with an EFI folder) nor ones labelled System Reserved or Recovery. The log names each
(`disk: ...: NTFS "Windows" (237 GB) can be read from`). They show up in Files, Import and
the apps; they are never a copy or backup target, Disks' erase doesn't list them, and the
one way to a writable device (`usb::writable`) refuses them. The internal disks themselves
moved to `disk::INTERNAL`, shared by Theos storage (which waits for it) and these readers
(which report an error if it's in use that moment). In QEMU a disk with an EFI partition
and an NTFS one showed the NTFS volume in Files, and the image was byte for byte the same
afterwards.

Checked with `tools/cdtest ntfs` on volumes made by Linux's `mkntfs` and filled through its
ntfs3 driver: 2,518 files (a 2,500-file folder, Unicode names, two files written in turns so
their clusters interleave, a file with holes, two LZNT1-compressed files) and, on 1 KiB
clusters, an 11 MB file in thousands of pieces behind an attribute list: every file read
whole and in 70,001-byte pieces and compared with the original. In QEMU an NTFS USB drive
opens in Files, and a disk with a FAT partition and two logical drives shows all three.
Not yet tried on a drive written by Windows itself.

## The internal disk

Theos drove SATA controllers in AHCI mode only (PCI class 01:06). Laptops ship with their
controller set to one of three modes in the firmware ("SATA Operation" on Dells), and only
AHCI looked like a disk to Theos:

- **RAID On** (class 01:04). Intel's Rapid Storage and AMD's RAID are AHCI underneath (the
  registers behind BAR 5), so `ahci.rs` drives them once the AHCI version register reads
  1.x. Dell's Latitudes ship this way. Disks holding Intel RAID metadata ("Intel Raid ISM
  Cfg Sig." near their end) make up a RAID volume, which is put back together (see "RAID
  volumes" above).
- **ATA / IDE** (class 01:01), `ide.rs`: two channels of up to two devices each, at the old
  fixed ports (0x1F0 / 0x170) or at BARs 0-3 in "native" mode. Disks are identified, CD/DVD
  drives (ATAPI) handed to `optical.rs` (see below), and data moves by bus-master DMA (BAR 4: a one-entry table and a
  64 KiB buffer, both below 4 GiB, from a small pool kept aside there because the heap on a
  16 GB machine lies above it) when the first block reads the same as through the data
  port; otherwise through the data port (PIO). 48-bit commands where the disk has them.
  Checked in QEMU with its PIIX IDE controller (`./test.sh --internal ide:<image>`): both
  disks found, using DMA, their partitions read in Disks.
- **AHCI**: as before, now with a log line for each port (link down, CD/DVD, disk).

Every storage controller found is logged (`disk: controller 8086:282a ... (RAID)`), so a disk
that doesn't appear can be explained from the log.

**Slow answers (2026-12-03).** Disks get the time the ATA standard asks for: 30 seconds for a
read or a write (a hard disk that was asleep takes several to spin up) and 60 for emptying its
cache. Before, SATA disks got 5 seconds for everything, and a save that took longer failed
("couldn't save") and left the port stuck, so every folder then looked empty until a restart;
nothing on the disk was harmed. Found in QEMU when the host was slow to write its image. Now
a command with no answer is tried once more after the port is recovered (its engine stopped
and started; the link reset with COMRESET if the drive still says it's busy), and both steps
are logged (`ahci: ... gave no answer`, `ahci: ... reset after no answer`). IDE and NVMe
reads and writes get 30 seconds too, and a failed flush is logged for every kind of disk.

- **Intel VMD** (2026-12-01, `vmd.rs`). Rapid Storage's "VMD" setting, on by default on most
  laptops with an 11th-generation Core or newer (and Intel servers), takes the NVMe drives off
  the PCI bus: they sit in a PCI domain of their own behind the VMD controller (8086:9A0B Tiger
  Lake, 467F Alder Lake, A77F Raptor Lake, 7D0B Meteor Lake, AD0B Arrow Lake, B60B, B06F,
  4C3D, and the servers' 201D and 28C0, as in Linux's `vmd.c`). The VMD's BAR 0 is that
  domain's configuration space (ECAM layout), BARs 2 and 4 the memory its devices' registers
  go in (BAR 4's first 8 KiB are the VMD's own). The domain's buses start at 0, 128 or 224 on
  chips with bus restrictions (VMCAP bit 0, VMCONFIG bits 8-9). `pci::Device` has a `domain`
  (0: the computer's bus) and reads and writes through the VMD for the others; `pci::scan`
  lists the drives behind each VMD after the rest, so the NVMe driver finds them as any
  other. The firmware normally leaves them set up (it started from them); a drive without an
  address in the VMD's windows gets one below 4 GiB, a bridge without bus numbers gets the
  next one, and the bridge in front of a moved drive has its window opened to it. Deep sleep
  saves and restores every domain's devices (the VMD's own first). Boot option `testvmd`
  moves QEMU's NVMe drives into a pretend VMD domain (reached through the main bus): the drive
  is found "behind the VMD", Theos storage on it is read and written, and it comes back after
  deep sleep. The VMD's own registers haven't been tried on a real laptop yet.

## The battery

Laptop batteries have no standard registers: each firmware supplies ACPI methods (`_BIF` or
`_BIX` for what the battery is, `_BST` for its state, `_PSR` for the charger) written in
AML, and those mostly talk to the embedded controller (EC), a small processor on its own I/O
ports. On the E6530 the EC sits at 0x930/0x934, not the usual 0x62/0x66, and its battery
methods read EC registers through an `EmbeddedControl` operation region.

So Theos runs the firmware's AML, as Windows and Linux do (`aml.rs`, `battery.rs`), with the
interpreter from the [acpi](https://github.com/rust-osdev/acpi) crate (vendored in
`vendor/acpi`):

1. At start, if the DSDT or an SSDT mentions a battery (PNP0C0A), a worker core loads them,
   initializes the namespace (`_STA`, `_INI`), finds the battery bays, chargers (ACPI0003)
   and the EC (PNP0C09, its ports from `_CRS`), connects the EC (an EmbeddedControl region
   handler doing the EC's read and write commands, then `_REG`) and reads everything.
2. Every 5 seconds a worker core reads `_STA`, `_BST` and `_PSR` again (`_BIF`/`_BIX` every
   5 minutes), and the taskbar and Settings show the result.
3. The interpreter never runs on the first core (it may wait on slow hardware). A panic
   inside it is caught (the panic handler jumps back to where `aml.rs` called it, with the
   registers saved there) and Theos carries on without the battery icon; boot option
   "batterycrashtest" checks that, and "nobattery" leaves the firmware's code alone.

`tools/acpitest` runs `battery.rs` on the Pi or a PC against other laptops' tables (from the
[linuxhw/ACPI](https://github.com/linuxhw/ACPI) collection of dumps people shared), with a
pretend EC. The crate's first try on 90 laptops of 18 makes: 35 worked. The problems found
were fixed in the vendored copy (listed in `vendor/acpi/README.theos.md`): EC regions never
reached their handler; `Not` and four other operations always failed; `Acquire` gave no
value; a method without `Return` threw its caller off; `ToString`, `Mid` and `Alias` failed
on real tables; and several panics. Now 86 of the 90 get through (the other four wait on
hardware the pretend one doesn't imitate, such as AMD's SMU mailbox), and a test machine
(`tools/acpitest/tests/basics`) checks the answers are right. In QEMU, which has no battery,
`./test.sh --acpi-table tools/acpitest/tests/qemu/battery.aml` adds one that runs down.

## The NVIDIA chip

With Optimus the NVIDIA chip is powered off until something asks for it, and its registers
then read all ones; Theos logged nonsense from them (a "Blackwell" with 4294967295 MiB). It
now sees the all-ones and leaves the chip alone.

# USB controllers

Theos drove USB 3 (xHCI) controllers fully and USB 2 (EHCI) ones for drives, printers,
phones and hubs, but keyboards and mice only on USB 3: EHCI had no interrupt transfers, and
USB 1 controllers weren't driven at all. So on the E6530 a mouse in a USB-2-only port did
nothing, and on PCs from before about 2010 (no USB 3, and slow devices on USB 1 controllers)
only a PS/2 keyboard worked. Since 2026-11-30 every kind is driven, all polled:

- **EHCI** (`ehci.rs`): interrupt transfers on the periodic schedule (a queue head per
  endpoint, asked every frame, split transactions for keyboards behind a USB 2 hub). A
  controller that only reaches the first 4 GiB used to be refused on PCs with more memory;
  its structures now live below 4 GiB and data goes through a buffer there.
- **UHCI** (`uhci.rs`), Intel and VIA: a frame list visiting one queue head per interrupt
  endpoint, then one for control and bulk transfers (TD chains, depth first, data toggles
  kept by Theos). The firmware's legacy keyboard emulation is switched off (PCI register
  0xC0), as Linux does.
- **OHCI** (`ohci.rs`), AMD, NVIDIA, SiS, ALi, Apple: control, bulk and periodic ED lists;
  each data stage is one TD of up to 8 KiB. Taken from the firmware with an ownership change
  request.
- **Companions**: a USB 2 controller hands full and low-speed devices plugged straight into
  its ports to the USB 1 controller sharing them; USB 1 controllers start after USB 2 ones so
  they pick those up. (Intel chipsets since 2010 put a hub inside instead; there the devices
  stay on USB 2 through the hub's transaction translator.)
- USB 1 controllers only reach the first 4 GiB, so data goes through buffers there.

Checked in QEMU (`./test.sh --usb-bus ehci|uhci|ohci|companion --usb kbd mouse disk:...`):
on each, the keyboard and mouse work and a USB drive is read. The log says which controller
each keyboard and mouse came in on ("usb: mouse on USB 1 controller 8086:7020 working").

## More kinds of input (2026-11-30)

Theos read USB keyboards and mice only in the fixed "boot" format, so anything else (a tablet,
a touch screen, a keyboard's media-key interface, a gamepad) was "no driver". `hid.rs` now
reads a device's report descriptor (usage pages, report IDs, variable and array fields,
logical ranges, the application collection each field is in) and turns reports into input:
keys (keyboard page, modifiers included), relative movement and buttons (mice), absolute
positions (tablets and touch screens: X/Y without the relative flag, the digitizer's tip
switch as the button; the first contact only), media keys (consumer page: volume, mute,
play/pause, next, previous, stop) and gamepads and joysticks (buttons, sticks past 60% of
their travel, hat switches) as keys. Xbox 360-style controllers (vendor class FF/5D/01) send
a fixed 20-byte report, read the same way. Xbox One controllers need a start-up message on an
interrupt OUT endpoint, which Theos's controllers don't do yet.

Laptops' own (PS/2) keyboards send media keys as E0 and a second byte that is also a letter's
(E0 30 is Volume Up, 30 is B), and Theos ignored the E0: Volume Up typed "b". The PS/2 driver
now turns those into media keys and drops the other extra keys.

Checked with `tools/hidtest` (descriptors of each kind, with the input each report must give)
and in QEMU: its USB tablet on USB 3 and USB 1 controllers (`--usb tablet`; clicks arrive,
reports parse; QEMU can't move an absolute pointer without a display), and the volume and mute
keys through its PS/2 keyboard.

## Scanners (2026-11-30)

Printer-scanners that print over IPP over USB (USB printer class, protocol 4) nearly always
scan over the same HTTP connection with eSCL (Apple's AirScan, Mopria Scan): `GET
/eSCL/ScannerCapabilities` (an XML list: make and model, resolutions, colour modes, formats,
the glass's size in 300ths of an inch), `POST /eSCL/ScanJobs` with ScanSettings (the whole
glass, RGB24, 300 dpi, JPEG; the answer's Location names the job), `GET /eSCL/ScannerStatus`
(the job's state and ImagesToTransfer) and `GET <job>/NextDocument` (the JPEG; 503 while not
ready, 404 when there are no more). This is what Linux's sane-airscan and ipp-usb do.

Theos asks each IPP-over-USB printer for its capabilities when it's plugged in; one that
answers gets a "Scan a photo" button in Printers. The scan is a small state machine stepped
from the desktop's loop: status once a second (quick answers), then the picture once the
scanner says it's ready (scanners that don't list their jobs get asked after 3 seconds), so
the pointer and screen keep moving while the glass is scanned. The JPEG goes into Photos,
"<date> Scans/Scan hh.mm.ss.jpg". Boot option `testscanner` adds a pretend scanner that answers
the same requests (busy for two status checks, then a picture); in QEMU the scan comes through
and is saved. Not yet tried on a real scanner.

**All the choices (2026-12-01)**: ScannerCapabilities is read per source: `Platen`
(PlatenInputCaps) and `Adf` (AdfSimplexInputCaps; two-sided if there's an AdfDuplexInputCaps or
an `AdfOption` Duplex), each with its own resolutions, colour modes (RGB24, Grayscale8) and
largest page, plus the formats (image/jpeg, application/pdf). ScanSettings then carries the
choices: `InputSource` Platen or Feeder, `scan:Duplex`, the ColorMode, X/YResolution, and the
ScanRegion (the whole glass, Letter 2550 x 3300, A4 2480 x 3508 or a 4 x 6 photo 1200 x 1800, in
300ths of an inch, within the source's largest). Quality buttons are the scanner's resolutions
nearest 150, 300 and 600 dpi. Before a feeder scan, ScannerStatus's `AdfState` is checked
(ScannerAdfEmpty, ScannerAdfJam, ScannerAdfDoorOpen become plain messages). A feeder job's
pages are fetched with NextDocument one after another (half a second apart) until it answers
404; each comes to the desktop as it arrives. Cancel sends `DELETE` to the job. Pictures go to
Photos as they come; for a PDF the JPEGs are kept and written as one PDF (`pdf::write::DocPdf`,
each JPEG embedded as it is, DCTDecode), with pages the size of the scanned region, into
Documents. Scanners that send only PDFs get each document saved as it comes. The Printers app
shows it all as rows of buttons on a Scan tab (beside Print for printer-scanners), packed closer
with shorter words when the window is small (800 x 600 screens). The pretend scanner now has a
two-sided feeder with two sheets in it and logs each request's settings; scans from the glass,
the feeder (two pages, one PDF), both sides (four), a two-page document from the glass and a
cancelled scan were checked in QEMU, and the PDFs open in poppler as Letter pages.

**Ink and toner**: Get-Printer-Attributes now also asks for `marker-names`, `marker-levels` and
`marker-colors`; the Print tab draws a bar per cartridge in its own colour (levels of 15% or
less in red; a negative level, which means the printer can't tell, shows "?").

## CD and DVD drives (2026-11-30)

`optical.rs`: drives found on SATA ports (signature 0xEB140101: IDENTIFY PACKET DEVICE, then
SCSI commands in ATAPI packets, the command at 0x40 of the command table, data by DMA through
the port's 64 KiB buffer) and on IDE channels (PACKET with the data through the data port, as
many bytes as the drive says each time). TEST UNIT READY every 1.5 s finds discs going in and
out (a "not ready" is cleared with REQUEST SENSE). For a disc: READ CAPACITY, READ TOC (format
0: tracks, with the data bit; format 5: CD-Text), READ (12) for data in 64 KiB pieces, READ CD
for audio (sector type CD-DA, user data only, 27 sectors of 2352 bytes at a time), READ DVD
STRUCTURE format 1 for CSS, START STOP UNIT to eject. While a disc is in it is one more
entry in `Usb::drives` (`Media::Disc`), so every app that reads USB drives reads discs.

File systems: `fs/iso.rs` (ISO 9660, Joliet's UCS-2 names, Rock Ridge NM names, files over
4 GB in several extents, a 512 KiB read-ahead since a disc command is slow) and
`fs/audiocd.rs` (each track as a WAV file with a LIST/INFO header made on the fly). A
DVD-Video disc's VTS_nn_1.VOB, _2, ... are laid one after another, so the top folder also
lists each film as one file spanning them.

Checked in QEMU with ISO images made by `mkimg iso` on its SATA (AHCI) and PIIX IDE CD drives:
files listed with their long names and read; a two-piece DVD film played whole. QEMU can't
emulate an audio CD, so `tools/cdtest` checks the audio side with a pretend disc (every sample
compared, the WAV files checked with ffprobe, CD-Text read) and boot option `testcd` gives a
pretend drive answering the same commands: Music lists its tracks with their CD-Text names and
copies them into FLAC files that it then plays. Not yet tried on a real drive.

**UDF** (2026-12-03, `fs/udf.rs`): a disc without ISO 9660 is UDF if sectors 16 on hold BEA01
then NSR02/NSR03. The anchor (sector 256, else the last, else 256 before it) gives the main
volume descriptor sequence: the primary volume descriptor's name, the partition descriptors,
and the logical volume descriptor (2048-byte blocks, the file set's place, the partition
maps). Maps: type 1 (physical), and type 2 "*UDF Virtual Partition" (write-once discs: the
virtual allocation table is the file entry in the last recorded sector, UDF 1.50's or 2.00's
form), "*UDF Sparable Partition" (read as physical; remapped packets aren't followed) and
"*UDF Metadata Partition" (2.50 on: the metadata file's extents carry the file system's own
blocks). The file set descriptor gives the root directory; file entries and extended file
entries give a file's size, time and allocation descriptors (short, long, continued in
allocation extent descriptors, unrecorded extents as zeros, or the data inside the entry);
directories are file identifier descriptors (names in OSTA compressed Unicode, 8 or 16 bits).
A disc with both is read as ISO 9660, as before. Checked with `tools/cdtest udf`: a
`genisoimage -udf` image with its ISO 9660 descriptors taken out (every file the same as the
folder it came from, read whole and in pieces), and empty `mkudffs` images of the CD-R
(virtual), BD-R UDF 2.50 (virtual), CD-RW (sparable) and DVD-RW kinds; in QEMU, Files lists
the UDF disc and Photos opens its pictures.

**USB CD/DVD drives** (2026-12-03): USB mass storage (Bulk-Only Transport, subclass 6 SCSI or
2/5 ATAPI; `msc.rs`) whose INQUIRY says peripheral type 5 isn't started as a disk (no waiting
for "ready", which an empty drive never is): it becomes one more `optical.rs` drive
(`Link::Usb`), and the same commands go through `MassStorage::packet`, at the command's own
length for SCSI drives (6, 10 or 12 bytes by its group) or padded to 12 for ATAPI ones, with a
20 s wait for a disc spinning up. Unplugged, it's marked gone and its disc leaves Files; the
next drive plugged in takes its place. Checked in QEMU (`usb-storage` on a `media=cdrom` drive,
plugged in after start, on xHCI and EHCI): ISO 9660 and DVD-Video discs read (photos
byte for byte), Eject, unplug and plug in again. (OVMF crashes at start with QEMU's
`usb-bot` + `scsi-cd`, before Theos runs, so the drive is plugged in later.) Not yet tried
on a real USB drive.

## Laptops: lid, sleep, brightness, touchpads, Bluetooth (2026-12-01)

**Firmware devices** (`laptop.rs`, run by `aml.rs` like the battery): the lid (PNP0C0D,
`_LID`), power and sleep buttons (PNP0C0C/PNP0C0E), the display output with `_BCL`/`_BCM`/
`_BQC` (the built-in screen's first: LCD or on 00:02.0) and HID-over-I2C devices
(PNP0C50/ACPI0C50: `_CRS` gives the I2C serial-bus connection, i.e. controller path, 7-bit
address and speed, and the GpioInt or Interrupt; `_DSM` function 1 with the HID-over-I2C UUID
gives the HID descriptor register; the controller's `_ADR`, `_CRS` and `FMCN`/`SSCN` its
location and timing). The interpreter now passes `Notify` on (vendor/acpi), so brightness keys
(0x86/0x87 on the output) and buttons arrive; the embedded controller's queued events are
read with its query command (0x84) and their `_Qxx` methods run, as an OS's SCI handler
would, polled each second or at once when the EC's status shows SCI_EVT. `tools/acpitest`
runs this over the 90-laptop corpus: all describe a lid, 86 have firmware brightness, and
22 gave a complete I2C touch device in the test's pretend environment (Intel LPSS on PCI or
in ACPI mode, AMD AMDI0010).

**Power button**: PWRBTN_EN/SLPBTN_EN set in PM1_EN (QEMU, like the spec, only reports
presses that are enabled), PWRBTN_STS/SLPBTN_STS polled and cleared in the main loop.
**Sleep** is a light one: screen black, backlight off, media paused, ATA STANDBY IMMEDIATE to
SATA and IDE disks, the main core halting between interrupts. S3 isn't used: on resume the
firmware doesn't re-initialise the graphics, and most laptops then need a native graphics
driver to light the panel. **Backlight** (`backlight.rs`): Intel graphics at 00:02.0, the
duty cycle in BLC_PWM_CPU_CTL with the scale in BLC_PWM_PCH_CTL2 (Sandy/Ivy Bridge), both in
BLC_PWM_PCH_CTL2 (LPT/SPT), or the CNP frequency/duty pair (0xC8254/0xC8258); otherwise the
firmware's `_BCM`, with `_DOS(4)` so it leaves brightness to the OS.

Checked in QEMU with `--acpi-table tools/acpitest/tests/qemu/laptop.aml` (a lid that closes
70 s after start and opens at 100, and a `_BCL`/`_BCM` screen): lid sleep and wake, the
power button (`--events power`), key and click wake, and brightness set and read back.

**I2C touchpads** (`i2c.rs`, `i2chid.rs`): the DesignWare controller (COMP_TYPE 0x44570140)
woken to D0, LPSS resets released (0x204 = 7), master mode at 400 kHz with the firmware's
counts, transfers through DATA_CMD with RESTART/STOP bits, reads paced to the receive FIFO.
HID over I2C: the 30-byte HID descriptor, SET_POWER on, RESET (waiting for the empty report),
the report descriptor, then for precision touchpads SET_REPORT of the Input Mode feature (3)
so they report fingers. Input is polled ~100 times a second (the attention pin isn't
followed; devices answer a read with nothing new with a zero length). `hid.rs` turns finger
reports into pointer movement, two-finger scrolling and taps (tools/hidtest has a precision
touchpad's descriptor and gestures). Not yet tried on a real laptop: QEMU has no I2C HID.

**Bluetooth** (`bt.rs`, transport in `usb.rs`): the adapter's interface E0/01/01 (or FF/01/01,
the vendor class Broadcom's adapters inside Dell, HP, Lenovo and other laptops report, e.g.
the BCM20702 in a Latitude E6530, 413c:8197): commands by
class control transfer, events from the interrupt endpoint (reassembled by length), ACL on
the bulk pair. Reset, event mask, simple pairing on, extended inquiry, page scan; inquiry
with names (EIR or Remote Name Request); Create Connection, Authentication Requested, link
key reply/negative reply, IO capability DisplayYesNo, user confirmation accepted, passkey
shown, link key kept; encryption; L2CAP signalling (connect, configure with MTU 672,
disconnect, information) for the HID control (17) and interrupt (19) channels, either side
opening them; SET_PROTOCOL boot, then boot keyboard and mouse reports. `tools/bttest` runs
the whole exchange against a pretend adapter and keyboard (pairing with a passkey, a key
press, reconnecting). Not yet tried on a real adapter: QEMU no longer emulates one.

**From the E6530 (2026-12-01)**: its log was 2,200 lines of the Bluetooth adapter set up and
dropped 731 times. On this Ivy Bridge laptop the internal devices (Bluetooth, webcam,
fingerprint reader) sit behind the chipset's rate-matching hubs on the USB 2 (EHCI)
controllers, and EHCI's `queue` only kept interrupt transfers waiting: the adapter's bulk IN
(incoming data) failed with "NoDevice", the setup was undone, and the next hub poll (four a
second) started over, so the log's start (and what else happened) was pushed out. Now EHCI
keeps a bulk IN transfer waiting the same way (its queue head on the asynchronous schedule
gets a qTD of its own); a hub port whose device can't be set up is tried three times, then
left alone until something is plugged in there again (one log line says so); and exactly the
same log line coming more than 40 times in a minute is kept only every 100th time, saying
how many were left out (`floodtest` boot option). Lines that differ, if only in a number (a
driver's table dumps, the clicks), all stay. The same log showed **shake to find** going off 37
times while moving between Settings' list on the left and its switches on the right on the
touchpad: it counted turns on both axes together and any stroke of 40 pixels. Now a turn counts
only after a stroke of at most a quarter of a second, and it takes four on one axis within 1.2
seconds.

## From the E6530 (2026-12-03)

Its log (build e4f2b14) showed the touchpad answering E7 73 03 0a, EC 88 08 1d: not Pinnacle
but **Rushmore** (Linux's alps_v3_rushmore_data, the Latitude E6230/E6430/E6530's), which Theos
left a mouse. Rushmore is now started as Linux's alps_hw_init_rushmore_v3 does: registers from
0xC2C0 (the pointing stick's passthrough and presence at 0xC2C8, set up as for Pinnacle), 0xC2CB
= 0, 0xC2C6 bit 1 cleared, 0xC2C9 = 0x64, absolute mode in 0xC2C4 bit 1; its packets are
Pinnacle's but the finger-count packet is marked in byte 5 bit 6, the count the larger of byte
5's bits 0-1 and 2-3, plus one (alps_decode_rushmore). Its HDMI ports showed no "detected"
strap at all ("dark outputs VGA"), so none was asked for a monitor; with every strap clear, all
three HDMI ports are now asked over GMBUS (only a monitor that answers is lit). Its three
microphone inputs were all called "Microphone jack": a jack whose location is "internal" is now
the built-in microphone, one on a separate chassis the docking station's, and each pin's
configuration is logged. The webcam (0c45:643f) is behind the rate-matching hub on EHCI, where
Theos had no isochronous transfers; since 2026-12-03 it has (see USB cameras below).

**The next log (build 177c563, the same day).** The webcam works: Camera streamed MJPEG at
1280x720 through the EHCI hub and saved a photo, so EHCI's isochronous transfers are proven on
real hardware. Theos started in 2636 ms (22978 ms after the power button; the rest is Dell's
firmware and the boot menu), of which USB took 1690 ms. The touchpad still refused its own
mode, and the cause was Theos's: command mode sends each hexadecimal digit as a mouse command,
and the table of those had B to F wrong (they are set-resolution 0 to 3 and scaling 1:1, as in
Linux's alps_v3_nibble_commands; Theos had a status request at B and the rest one place late).
Pinnacle's registers (0x0004, 0x0159...) use none of those digits, Rushmore's (0xC2C4...) do,
so only Rushmore failed. Fixed; a refusal now logs the step it stopped at. Also: a pad
answering E7 73 02 64 with EC's third byte 8A is ALPS version 4, a different protocol, and is
no longer taken for Rushmore; and the stick's own packets only set its buttons once a button
has been seen in one (most models report them in the touchpad's packets, so the stick's said
"none" and let go of a held button while the stick moved). At the desktop with nothing
running the processor drew 13.6 W (package 41 degrees C): the cores halt but don't reach the
deeper idle states yet. The SD slot (O2 Micro 1217:8221) was found, empty.

**The evening's log (build 8209467).** The touchpad is in its own mode ("ALPS (version 3,
Rushmore) in its own mode, two fingers scroll"). Deep idle was tried and kept ("deep idle works
here"): the package drew 13.6 W in the first minute and 6.0 to 7.7 W after it, music and the
sound editor included. The disk reports itself ("T-FORCE 256GB: Health: good, 278 hours of
use, 0% of its life used"). Start took 2774 ms. The camera, Voice Recorder (built-in
microphone), Books and reading aloud were used without trouble.

No second monitor was found, on any socket, and the reason is most likely the laptop's
wiring: the Intel chip's HDMI and DisplayPort ports all read "not on this board", and other
owners of the E6430 and E6530 with the NVIDIA option find the same under Linux (VGA works
with the Intel driver, HDMI and the dock's digital sockets don't). Those sockets belong to
the NVIDIA NVS 5200M, which the firmware leaves untouched. So two things were done:
- **VGA** (the Intel chip's): the chipset's load test for the VGA socket is switched on (it
  tells whether a monitor's 75 ohm loads hang on the colour lines), so a monitor that
  doesn't answer with an EDID (a cable or switch box without the data lines) is still found,
  and lit at 1024 x 768 after three looks in a row. What the sockets say is logged when it
  changes and written again whenever the diagnostics are saved (F12, then S), so a log saved
  with the monitor plugged in shows what Theos saw at that moment.
- **The NVIDIA chip**: a first stage that only looks (`nvidia/optimus.rs`, see
  [graphics.md](graphics.md)): why its registers don't answer and whether switching its
  register window and power state on makes them, whether the firmware started it, and its
  VBIOS, which such a chip doesn't carry itself: the laptop's firmware hands it out through
  the ACPI method `_ROM`. From that, the list of sockets the chip really has, each one's
  hot-plug pin and the monitor's EDID over its I2C lines. Saved with F12, then S
  (NVVBIOS.ROM, NVREGS.BIN, NVEDIDn.BIN), it is what lighting the HDMI socket will be
  built from.

**Later that evening (build ad16714): VGA works.** A monitor on the VGA socket was lit and
the desktop spread onto it: the first time the Intel second-monitor driver ran on real
hardware. No log came back with the stick (nothing had been saved with F12, S), so the
NVIDIA chip's side is still unseen. Since then the log saves itself: as LASTLOG.TXT when
Theos is turned off or restarted from its menu, and once after a second graphics chip has
been looked at. And the next stage is in place for when the chip's VBIOS arrives: starting
it from its scripts ([graphics.md](graphics.md), stage 2).

**2026-12-05 (build 86cf4bc): the NVIDIA chip starts, and the HDMI monitor is read.** Its
VBIOS came from the firmware's `_ROM` (59 KiB in 69 ms); its six start-up scripts ran (472
register writes, 88 ms) and the chip said it was started, with 1 GiB of video memory. The
DCB lists LVDS, two DisplayPort and three TMDS outputs and a VGA; the HDMI socket (TMDS on
output resource 3) read the monitor plugged into it, an LG UltraGear, 2560 x 1440 at 100 Hz.
The same log: the Centrino 6205's Wi-Fi joined the house's WPA2 network and got an address
(see [network.md](network.md)).

So the next stage lights it (`nvidia/evo.rs`): as soon as the chip has started with an HDMI
or DVI monitor answering, the display engine's memory is set up in video memory (an object
table and a context DMA over all of it), its core channel started with a command buffer in
system memory, the head and the output set (1920 x 1080 at 60 Hz, which the monitor lists
and one TMDS link carries; its native mode needs 241 MHz or more), and the engine's three
supervisor requests answered: the pixel clock from the VBIOS's PLL table (version 0x40:
reference 27 MHz; 148.5 MHz is N 32 and a half, M 1, P 6) and the HDMI output's own scripts
for that clock (34 register writes to the output's drive settings, checked on the real VBIOS
on the host: every opcode known, every script followed to its end). A test picture goes up
first; then BAR1 is made to show it (an instance block, a page directory and a table of 4 KiB
pages, nouveau's gf100 code), checked with one pixel, and the desktop spreads onto the
monitor. *Written from nouveau without the chip: waiting for the next log.*

**The next log (2026-12-06, build 5e86a29): the monitor stayed dark, and why.** Everything up
to the core channel went as written (video memory kept what was written, the object table,
the channel started), then: "the display engine refused a command: channel 0, method 0x0000,
value 0xffff8001". No command sent has that value: it's the top half of a kernel address
(the laptop has 16 GiB, and Theos's heap is above 4 GiB), and the register snapshot saved
with the log shows the engine 32 bytes into a buffer and refusing method 4 next. So the
engine wasn't reading the command buffer: given a buffer at 0x1_01a4_e000 in the computer's
memory, it read some other page, one holding addresses. (nouveau gives 40 bits of address
there; why this chip behind an Optimus bridge reads elsewhere isn't known.)

So the command buffer is in video memory now (nouveau has that as an option,
`kms_vram_pushbuf`, and uses it on newer chips): written through the BAR0 window like the
rest, flushed, and the chip never reads the computer's memory at all. And before any mode is
set, one command that changes nothing is sent: the engine must take it without complaint
and read exactly that far; if it doesn't, the computer's memory below 4 GiB is tried, then
anywhere, and the log says which the engine reads right. A command the engine refuses no
longer ends the try: each is said (method, value, kind) and passed over, so one log tells
all of them and the rest may still light the monitor. Two values were put as nouveau has
them while checking the list against its sources again: the output's pixel depth (left at
its default for TMDS) and the colour saturation (1024, where 2047 was sent).

`tools/nvtest <NVVBIOS.ROM> light` runs all of this on the host against a pretend display
engine (a model of the core channel from nouveau's class headers: it reads the buffer from
where it was told, refuses methods the class lacks and names not in the object table, makes
the three supervisor requests, and shows BAR1 through the page tables), with the laptop's
real VBIOS: its PLL table and its HDMI scripts. 15 checks: lit from video memory with
nothing refused and the capabilities read; the fall-back when video memory is read wrong;
saying so when nowhere works; a refused command passed over; and, with the engine set to
refuse the update as "invalid state" until it has the cursor channels, the base channel
allowed, or the base channel started, the driver trying each in turn and lighting (or, if
nothing helps, saying so with every refusal's code). It checks the driver against itself
and nouveau's headers, not against the chip: *waiting for the next log* (the 6 and 7
December logs: the update refused as invalid state, code 0x0e; see graphics.md).

## Touch screens (2026-12-03)

`hid.rs` tells a touch screen (digitizer application usage 0x04) from a touchpad (0x05) and
from pens and tablets: its fingers are read like a precision touchpad's (each finger
collection's tip, confidence, contact ID, X and Y; a report with contact count 0 continues the
one before), sorted by contact ID and scaled to 0..65535, and sent as `Out::Touch` (how many,
the first two). `ps2.rs` queues them and, in `pop`, places them on the first screen (the
laptop's own panel) rather than across an extended desktop, and runs `touch.rs`: a tap (lifted
within 650 ms, moved no more than 14 pixels) is a left click where it touched; held still 650
ms, a right click (from the main loop's tick); moving within 300 ms where the desktop says
things scroll (`Desktop::publish_touch_areas` after each drawing: windows top down, title bars
drag, Photos by mode) turns into wheel notches every 36 pixels, the page following the finger;
elsewhere, or after holding first, a mouse drag; on a photo being viewed a quick sideways swipe
is the Right or Left arrow. Two fingers: their centre's movement scrolls; lifted within 400 ms
without moving, a right click. `tools/hidtest` has a Windows-style multi-touch screen
descriptor and every gesture; boot option `testtouch` sends pretend touches through the queue
in QEMU (which has no USB or I2C touch screen): the taps open Settings and the swipe scrolls it.
Pinch: once two fingers' distance has changed by more than 28 pixels (before their centre has
moved that far) they zoom instead of scrolling, a step every 40 pixels, sent as Ctrl and = or -
(Photos' new viewer zoom, PDF and Paint). The on-screen keyboard (`osk.rs`) is offered in the
taskbar once a touch screen has been used; its keys are injected as scancodes into the same
queue. Not yet tried on a real touch screen.

## Bluetooth firmware and Low Energy (2026-12-02)

**Firmware** (`btfw.rs`, sent by `usb.rs`): for Intel adapters (vendor 8087) and Realtek-based
ones (vendor 0bda and the makers that use its chips), before the usual start-up. Intel, as
Linux's btintel.c: Read Version (0xfc05 with 0xff); the old answer (10 bytes, platform 0x37)
gives the hardware variant, revisions and firmware variant (0x06 bootloader, 0x23 running),
variants 0x0b/0x0c needing Read Boot Params (0xfc0d) for dev_revid; the TLV answer gives CNVi
and CNVr top (the name ibt-XXXX-YYYY from their type and step, byte-swapped), CNVi BT (the
variant), image type (1 bootloader, 3 running) and the secure boot engine (RSA or ECDSA). The
.sfi goes in secure-send commands (0xfc09, on the bulk OUT endpoint while in the bootloader,
one at a time): the CSS header, key and signature (RSA at 0, 128, 388; ECDSA at 644, 772, 868),
then the commands from 644 (or 964) in fragments ending on 4-byte boundaries, Write Boot Params
(0xfc0e) among them giving the boot address. The vendor event 0x06 says it arrived; Intel Reset
(0xfc01: patch on, boot option 1, the address) starts it, vendor event 0x02 says it runs; the
.ddc entries follow (0xfc8b). Realtek, as btrtl.c: Read Local Version (manufacturer 93, LMP
subversion, HCI revision and version choose the files), Read ROM Version (0xfc6d), the patch
for chip id ROM+1 from the epatch v1 file ("Realtech", its last 4 bytes replaced by the
firmware version) or v2 ("RTBTCore": the snippet and dummy-header sections' subsections for
that ROM version, by priority), the configuration appended, in 252-byte numbered fragments
(0xfc20). `tools/get-bt-firmware.sh` fetches the files from linux-firmware (6 MB, with its
licences and a links.txt for the names that are links there) and `make-usb.sh` puts them on
the stick; `usb.rs` reads `firmware/<name>` from the stick or any drive.

**Low Energy** (`btle.rs`, in `bt.rs`): LE events on at start; searching also scans (active),
and advertisements offering the HID service (0x1812) or with a keyboard's or mouse's
appearance are listed. Pairing a found one: LE Create Connection, then legacy pairing over SMP
(display only, bonding with MITM: Just Works for a mouse, a passkey shown for a keyboard;
c1/s1 from a software AES-128, checked against FIPS 197 and the core specification's
examples), encryption with the short-term key, the long-term key, EDIV and rand kept (LE lines
in Bluetooth.txt). Then GATT: Find By Type Value for the HID service, Read By Type for its
characteristics, Protocol Mode set to boot (Write Without Response), Find Information for each
boot report's CCCD, notifications on; boot keyboard and mouse reports become key presses and
pointer movement. Known devices: the adapter's filter list holds them and LE Create Connection
waits on it, so one connects as soon as it advertises; it's encrypted with its long-term key
and set up again. `tools/bttest` runs the firmware loads and a whole LE pairing, report and
reconnection against pretend devices. No real Intel, Realtek or LE device tried yet.

## Microphones and cameras (2026-12-02)

**HD Audio inputs** (`hda.rs`): pins that take input (pin capability bit 5) configured as Mic
In (0xA) or Line In (8), not "no connection"; a route from each recording converter (ADC,
widget type 1) through mixers and selectors to the pin (depth first). Recording: every widget
on the route powered (D0), its connection selected (not for mixers) and input amplifier
unmuted, the ADC on stream tag 2 with 48 kHz 16-bit stereo, the pin's control "input" with
the microphone bias (VRefEn 80 %, else 50 %, else 100 %) and its own amplifier at about
+20 dB for a microphone; the controller's first input stream descriptor with a one-second ring
in two halves, read from its link position. The automatic choice: a USB microphone, a
microphone plugged into a jack (presence detect), the built-in one, an undetectable jack, line
in.

**USB microphones** (`usbaudio.rs`): the streaming interfaces' formats are now kept by
direction (IN endpoints record); a capture-only device (a USB microphone) is recognised too.
Recording: SET_INTERFACE to the capture setting, the rate set (Audio Class 1: on the endpoint;
2: on the clock source), isochronous IN packets each with their own event (`xhci.rs`'s
`isoch_trbs`, endpoint type 5) so every packet's length is known, about 40 queued; samples (16,
24 or 32-bit, mono or stereo) turned into 16-bit stereo for `hda::record_take`.

**USB cameras** (`uvc.rs`): the video function (class 0x0E): its control interface's UVC
version, the streaming interface's MJPEG (subtype 6/7) and uncompressed YUY2 (4/5, GUID
YUY2) formats and frames, and its alternate settings' isochronous IN endpoints. The setting
with the largest endpoint (max packet x extra transactions) is configured when the camera is
plugged in. When the Camera app opens: VS_PROBE_CONTROL SET_CUR (format, frame nearest 640 x
480, its default interval, at most 30 frames a second) and GET_CUR, VS_COMMIT_CONTROL SET_CUR,
SET_INTERFACE; 32 packets queued (high-bandwidth packets tell the controller their transaction
count in the TRB's TLBPC field). Payload headers: the frame ID bit and end-of-frame end a
picture, the error bit throws it away; Motion-JPEG pictures get the standard Huffman tables if
they left them out (`video/avi.rs`), YUY2 is turned into colours (BT.601).

On EHCI (2026-12-03, for the E6530's camera): a high-speed device's isochronous IN endpoint
gets a ring of 16 iTDs (in the controller's pool, between the setup packets and the frame
list), each with a 28 KiB bounce buffer: its 7 page pointers carry the device address,
endpoint, direction, max packet size and transactions per micro-frame (Mult); micro-frame u's
transaction uses bytes u x 3072 of it. A packet asked for goes in the next service interval at
least two frames ahead (past any isochronous scheduling threshold) and no further than the
ring reaches; an iTD is put first in its frame's frame-list entry (ahead of the interrupt queue
heads, whose chain head the driver now keeps, so adding a keyboard doesn't overwrite the
iTDs) and taken out once its frame is over and its packets collected. The length the
controller writes back is what arrived; a transaction still active after its frame, or with
an error bit, counts as empty. FRINDEX's 14 bits are carried into a 64-bit micro-frame count.
QEMU has no high-speed isochronous device, so this is untested until the E6530 tries it.
Checked: QEMU's `hda-micro` (`test.sh --sound --mic`; QEMU records
silence) through the Voice Recorder to a kept FLAC file; the Camera app with boot option
`testcamera`; no real microphone, USB microphone or camera tried yet.

## SD card slots and eMMC (2026-12-02)

`sdhci.rs` drives SD host controllers (PCI class 08:05; each slot has its own BAR, the count
and first BAR in config register 0x40). Per slot: software reset, the capabilities (base
clock, SDMA, high speed, voltages, embedded or removable), power at the highest voltage
offered, a 400 kHz clock, interrupts on but not signalled (polled). The card: CMD0; CMD8
(0x1AA: SD version 2); CMD55+ACMD41 with HCS until ready (SD), or CMD1 0x40FF8080 (MMC/eMMC);
CMD2 (CID: the product name), CMD3 (SD: its RCA; MMC: given RCA 1), CMD9 (CSD: version 2's
C_SIZE x 512 KiB, version 1's C_SIZE/C_SIZE_MULT/READ_BL_LEN; the controller leaves out R2's
CRC byte, so the 120 bits are shifted up 8), CMD7, CMD16 512 for byte-addressed cards, four
data lines (ACMD6 2, or eMMC's SWITCH of BUS_WIDTH), eMMC's EXT_CSD (CMD8) for SEC_COUNT, and
high speed where the controller has it (SD CMD6 0x80FFFFF1 checking function group 1, or eMMC
HS_TIMING) at 50/52 MHz, else 25/26. Blocks: CMD17/18 and CMD24/25 by SDMA with auto CMD12,
through a 512 KiB bounce buffer below 4 GiB aligned to SDMA's 512 KiB boundary. The write
protect switch (present state bit 19) makes the card read only.

eMMC (an MMC card, or anything in an embedded slot) becomes an internal disk (`disk.rs`, kind
"eMMC"); removable slots go to `usb.rs` (as CD drives do), which looks at the card-inserted
bit twice a second and adds the card to the drives (`Media::Card`), with writes for Files and
Disks through the same path as other USB drives. Checked in QEMU (`test.sh --internal
sd:<image>`, QEMU's sdhci-pci with an sd-card): a FAT32 camera card from `tools/mkimg`
listed in Import and read file by file (every byte matching mkimg's manifest), and
`selftest=card` writing a 300 KB file to FAT32 and exFAT cards and reading it back (mkimg's
fatcheck finds the FAT32 card intact afterwards), also on the 64-bit ARM build with uncached
DMA buffers (`--arm --tcg`, boot option `uncacheddma`, as on a Pi 4). The Raspberry Pi 4's slot
(EMMC2, not on PCI, at 0xFE340000) goes through `init_mmio`, its base clock from the firmware's
mailbox ("get clock rate" for clock 12); with a card in at start it's the Pi's own disk. eMMC
isn't emulated by this QEMU, and no real slot has been tried yet. Not done: Realtek's PCIe card readers (rtsx: their own registers, not
SDHCI), SDR50/SDR104 (1.8 V signalling), eMMC's 8-bit bus and HS200.

## PS/2 touchpads and the E6530's second monitor (2026-12-02)

The E6530's log showed its touchpad as a plain PS/2 mouse (no wheel), so it couldn't scroll,
and nothing about the HDMI and VGA sockets.

**PS/2 touchpads** (`ps2.rs` finds and starts them, `pstouch.rs` decodes): before the wheel
mouse's magic sequence, `ps2::init` asks what's on the mouse port and logs every answer
(`touchpad: id ..., E6 ..., E7 ..., EC ...`). Synaptics answers "identify" (the special
sequence: E6 then four E8s carrying 2 bits each, then E9) with 0x47 in the middle; it's put in
absolute mode with W reports (mode 0xC1) when its capabilities say it has the extended ones.
ALPS answers the "E6 report" (E8 00, three E6, E9) with 00 00 64 or 0a (as plain mice do too)
and tells its kind in the E7 and EC reports: E7 73 02 64 with EC 88 07 90-9d is version 3,
"Pinnacle", the E6530's DualPoint. That one is started as Linux's `alps_hw_init_v3` does: in
"command mode" (EC three times, numbers sent a nibble at a time as mouse commands) register
0x0008 bit 7 says a pointing stick is there, which is given its packet format (passthrough
on, its E7 report, E6 three times, nibbles 9 and 4, register 0x0008 = 0x82, passthrough off);
then absolute mode (register 0x0004 |= 6), registers 0x0006 and 0x0007 bit 0, 0x0144 = 4,
0x0159 = 3, 0x0163 = 3, 0x0162 = 4, 100 packets a second. If anything doesn't answer as it
should, the touchpad is left a mouse.

The interrupt handler only gathers bytes into whole packets (ALPS: 6 bytes, first byte
xxxx1111 and the rest with bit 7 clear, or a plain 3-byte mouse packet from the stick or an
external mouse; Synaptics: 6 bytes, checked at bytes 0 and 3) and queues them with the time;
`ps2::pop` decodes them in the main loop. ALPS position packets give x 0-2047, y and pressure;
one with bit 6 of byte 4 set is followed by a finger-count packet (bit 6 of byte 0), so two
fingers are known; stick packets end in 0x3f (movement an eighth, as Linux scales it).
Synaptics gives x, y (upward), pressure and W (0 two fingers, 1 three, 4 and up one; 3 a
stick's packet passed through). The fingers then go through the same gesture code as I2C and
USB touchpads (`hid::Gestures`): one finger moves, two scroll (the page follows the fingers),
a quick tap clicks, a two-finger tap right-clicks; the physical buttons (the pad's and the
stick's) are added. `tools/hidtest` checks the decoding with made-up packets, and boot option
`testtouchpad` sends a pretend ALPS touchpad's packets through the kernel's queue in QEMU. Deep
sleep's wake runs `ps2::init` again, so the touchpad is set up again.

**Second monitor** on the E6530's Intel HD 4000: see [graphics.md](graphics.md) (Intel driver).
Lit on pipe B through FDI and the chipset's transcoder B, from the HDMI port (DVI mode) or VGA.

## Deep sleep (S3) and the Intel driver (2026-12-01)

**Deep sleep** (`sleep.rs`, `power.rs`, `smp.rs`): the firmware's `\_S3_` gives the sleep types;
the FACS waking vector points at four pages below 1 MB (free in the boot memory map; Theos's
heap doesn't use them). Going to sleep: media stopped, USB controllers and HD Audio stopped
(they'd write into memory), the panel's Intel registers kept, `\_PTS(3)`, the worker cores
parked (they finish what they're doing; deep sleep is skipped if one doesn't within 3 s),
every PCI device's configuration header saved, CR0/CR3/CR4/EFER/XCR0, GDT, IDT, segment and
task registers, PAT and MTRRs saved, `wbinvd`, SLP_TYP|SLP_EN. Waking: the firmware jumps to
the trampoline in real mode; it loads a small GDT, enters protected mode, then long mode with a
page table that is Theos's top level plus the first 2 MiB mapped where they are, and jumps to
`resume_entry`, which restores the control registers first (SSE/AVX before any compiled code),
Theos's stack, GDT, IDT, CS, the task register (its descriptor's busy bit cleared), PAT and
MTRRs, and the time-stamp counter's offset (it restarts from 0), then returns from `suspend`.
After that: the local APIC (LINT0 ExtINT, LINT1 NMI), PIC and PIT; PCI headers written back
(each device woken to D0 first, the command register last); ACPI mode and the button enables;
the worker cores started with INIT and two STARTUPs at the same trampoline, each with a fresh
stack, GDT and TSS; `\_WAK(3)`; then the devices as at start: internal disks (AHCI, IDE, NVMe)
re-probed and swapped in, a new USB stack (Theos's stick found again and the library pointed
at its new id), HD Audio, the PS/2 controller (with interrupts off, so the handler doesn't take
the mouse's replies; 8 counts/mm and 1:1 scaling set explicitly, as the mouse comes back at
its defaults), and the screen: QEMU's Bochs graphics get their mode back (and are unblanked:
the VGA attribute controller's palette-source bit, as Linux's bochs driver sets it), Intel's
panel is lit by the driver, and the whole picture is sent again.

**The keyboard after waking**: the 8042 controller's configuration byte as the firmware left
it at start is kept and written back after deep sleep, with scan code translation on and both
ports' clocks running, and the keyboard is told to scan again (F4), as Linux's i8042 driver
does on resume: QEMU's firmware (and likely others) leave translation off after S3, and the
keyboard's codes then came in scan code set 2, which Theos doesn't read (the mouse still
worked).
**Lid wake**: before `\_PTS` the lid device's `_DSW(1, 3, 3)` (or the older `_PSW(1)`) arms it,
and the GPE its `_PRW` names gets its enable bit set in the GPE0 block just before SLP_EN
(other GPEs are cleared, so nothing else wakes it); `_WAK` time disarms it again.
**When waking fails**: the settings get `deep_pending` and the log is saved as SLEEPLOG.TXT
before sleeping; it's cleared once the screen is back. If Theos starts with it still set, the
last deep sleep never returned: deep sleep is switched off (light sleep from then on) with a
notice. The PS/2 keyboard's lights mark how far it got, for a screen that stays dark:
Scroll Lock alone while getting ready (sleep itself switches the keyboard off), Caps Lock
when `suspend` returns, Num Lock after `\_WAK`, Scroll Lock once the devices are
back, all off with the screen.

Checked in QEMU (q35, OVMF, `--events wake` and `status`, which prints QEMU's run state:
"suspended" while asleep): two sleeps in a row; the screen, pointer and keyboard back;
the library read from SATA and from NVMe afterwards; HD Audio set up again; the firmware's
`_PTS`/`_WAK` (with the battery test table) and battery readings on the restarted cores;
the lid closing and arming its wake GPE (`laptop.aml` has a `_PRW` and `_PSW`); a sleep
that never returned (QEMU stopped while suspended, then booted again from the same stick):
the notice and light sleep; both firmwares (OVMF and SeaBIOS) with four cores and Theos's
memory above 4 GiB. The trampoline starts with a far jump that sets its own segment, so
firmware entering at 0:vector instead of the spec's vector>>4:vector&15 works too. A Dell
Latitude E6530 (Ivy Bridge, BIOS A22) needed switching off after a deep sleep, while light
sleep woke fine; no log from that sleep, hence SLEEPLOG.TXT and the lights.

**Intel driver** (`intel.rs`): generation from the device ID (Sandy Bridge ... Raptor Lake; the
Atom display engines are left alone). State: on DDI chips each transcoder's TRANS_DDI_FUNC_CTL
(enable, DDI port, mode HDMI/DVI/DP/FDI; the eDP transcoder's input pipe), its timings and
the port width from DDI_BUF_CTL; on Sandy/Ivy Bridge each CPU pipe and the chipset ports
(PCH_LVDS, CPU DP_A for eDP, PCH DP B-D, HDMI B-D, ADPA). EDID through GMBUS (PCH 0xC5100:
pin 2 VGA, 3 LVDS, 4/5/6 ports C/B/D; by port on Ice Lake and later): an offset write and a
128-byte read with SW_RDY/WAIT/STOP. **Panel after deep sleep**: before sleeping the registers
that make up the panel's picture are kept; afterwards:
- Skylake to Comet Lake (eDP on port A, eDP transcoder): the chipset reset handshake, power
  well 1 and misc I/O, then every well the firmware's or a driver's request register had on
  plus port A's I/O well, requested by the driver; DPLL_CTRL1, CDCLK_CTL, DPLL0 (LCPLL1) locked,
  DPLL_CTRL2, DBUF; panel power with its delays; port A's buffer translation tables, then link
  training: the panel told D0, the link rate (from DPLL0's setting) and lanes over AUX, the
  port enabled with its old swing, TPS1 and TPS2 on both sides, idle, normal; the transcoder's
  timings, M/N, MSA, pipe source and scaler, TRANS_DDI_FUNC_CTL and PIPECONF; the plane's DDB
  allocation and watermarks, layout and surface; the backlight.
- Sandy/Ivy Bridge (LVDS or CPU eDP): the PCH DPLL and dividers, FDI PLLs, the CPU pipe running,
  FDI trained by hand (pattern 1 until bit lock trying i915's four swing/emphasis levels, then
  pattern 2 until symbol lock; the transmitter's pattern field is bits 9:8 on Ivy Bridge and
  29:28 on Sandy Bridge), the PCH transcoder, the port, panel power, watermarks, the plane and
  the backlight.
Then the pipe's frame counter must move; if it doesn't, the log goes to the stick and Theos
restarts. None of this has run on real hardware yet (QEMU has no Intel graphics); on Intel,
deep sleep is used only once chosen in Settings.


## Hibernation (2026-12-09)

Sleep that survives the power going (`hibernate.rs`, with `sleep.rs`'s saved state; PCs
only). Written and checked in QEMU; **not yet tried on a real PC**.

**Putting memory aside.** Hibernate does what deep sleep does up to the moment of sleeping:
media and USB stopped, the worker cores parked, every PCI device's header saved, the
processor's state saved (`sleep::checkpoint`, which is `suspend`'s first half: it returns
twice, like C's `setjmp`). Then, instead of sleeping, it copies every page that holds
something into a buffer made beforehand: the kernel and what the boot loader left (its page
tables, the first core's stack: about 96 MiB in QEMU), and the heap's and the low pool's
blocks in use. The allocator lists its free blocks (`Tlsf::for_each_free`) and pages wholly
inside one are left out; the buffer itself is left out; a run of pages of zeros is only
noted. Nothing is allocated between saving the state and the end of the copy. Then Theos
wakes its devices exactly as after deep sleep, writes the buffer to its file, and switches
off (ACPI S5: a plain power-off, nothing asked of the firmware).

**The file** is `Hibernate.sys` at the top of Theos storage, made *before* the copy with
room for everything in use and 48 MiB more, and written afterwards where it already lies
(`ExFat::overwrite_part`: data sectors only). So the disk's bookkeeping on the disk is
exactly what the saved memory believes it is, and nothing else is written to Theos storage
after the copy (the session's log goes to the stick before it). Its first page: a mark, the
build, where to jump back in and with which page table, the runs of pages (page number,
count, zeros or data), a check sum of the data (XXH64), and what must still be the same:
the direct map's offset, where the firmware keeps its ACPI tables, the screen's address and
shape, the two pools' places, and Theos storage's free room and a check sum of the names
and sizes at its top.

**Coming back.** A start gets as far as Theos storage (just before the settings are read),
finds the file with its mark, and checks all of the above; every page must also still be
memory the firmware gives Theos. It reads the pages into one stretch of spare memory: a
page whose place is inside the stretch goes straight there; any other goes into a spare
page of the stretch with a note (from, to). The first page is then written back without
its mark, so the file is used once whatever happens next. USB is stopped, the other cores
reset (INIT: they run nothing until started again), every device's bus mastering switched
off, and Theos jumps to 40 instructions in a page of their own, with their own stack, notes
and page table (all of memory mapped where it is, in the lower half of addresses, which
Theos doesn't otherwise use): they copy each noted page to its place, take the saved
Theos's half of the address space into their table, and jump to `sleep::resume_entry`, where
deep sleep's wake-up arrives. Everything from there is the deep-sleep wake path: registers,
interrupts, PCI devices, the cores started again, the devices set up again; the saved
`checkpoint` returns the second time and Hibernate's code knows it's back. If anything
doesn't match, Theos starts afresh, says why in a notice, and removes the file.

Measured in QEMU (TCG, 1 GiB, two cores, a SATA disk, Writer open with an unsaved line):
101 MiB put aside in 2.3 s and written in 1.7 s more; coming back, 115 MiB read in 6.8 s,
the line still there and typing going on. Test: `./test.sh --internal sata:<a library
image> --cmdline open=Writer ...` twice with the same image: the first run clicks the power
button and Hibernate (QEMU exits), the second must log `hibernate: back`.

**First try on a real PC (Latitude E6530, 2026-12-09, build 4cc14bb).** Writer open, then
Hibernate: it switched off, and switched on again it came back: the saved Theos carried on,
set its devices up again (USB, the disks, sound, the touchpad), and took F12 and S from the
keyboard to save its log. But the screen flashed and stayed dark. The log said why: `intel:
panel back after deep sleep`. Coming back had run deep sleep's steps for lighting the
panel (PLLs, the FDI link trained again, the pipe, the port, panel power), which are for a
chip that was reset; after a start from power-off the firmware has lit the panel already,
and doing them to a picture that's showing took it apart. Now `intel::after_sleep` looks
first: pipe on, plane on, panel power on means lit, and it leaves the panel as it is,
putting back only the brightness (its registers, and the firmware's level through
`backlight::set`). Also after coming back: the blitter's way to the screen is checked
afresh as at start (`intelgt::screen_target`; the processor draws if it doesn't hold), the
network card is started again (its power was cut), and a person's PIN is asked for as after
sleep. The same Theos also failed nowhere else that the log shows; whether the picture now
comes back is for the next try.

Not done: ARM; a computer with too little free memory to hold the copy (it says so); doing
it by itself when a laptop's battery is nearly empty; and the hardware cases only a real PC
shows (a firmware that lays memory out differently from one start to the next would make
every coming-back start afresh instead, with the notice saying so).

## One app failing without the rest (2026-12-09)

`guard.rs`. Theos stays one program in one address space (no processes, no copying between
them): what changed is that a failure has somewhere to go back to.

- **The line.** `guard::run(name, work)` saves the registers a call keeps, the stack pointer
  and the return address (`call_saving`: `setjmp` by another name, a dozen moves) and calls
  the work. The panic handler asks `guard::catch` first: if this core is inside a `run`, it
  jumps back there (`jump_back`) and `run` returns None. Processor faults arrive the same
  way, since every exception handler panics with what happened. Interrupts are put back as
  they were at the line (a fault comes in with them off). This is the mechanism the
  firmware's battery code had for itself since the first laptop round; it's now the
  kernel's, one slot a core.
- **What's behind it.** The desktop's four ways into an app (`draw_body`, `app_press`,
  `app_key`, `app_wheel`) and the ticks of the apps that work in them (Videos, Music, the
  editors, Books, the 3D apps, Experiments). A failed app isn't called again that turn; at
  the next tick its window is removed and its state replaced by a new one. The old state is
  left where it is, never dropped (it may be half changed), so what it held stays allocated:
  the price of not having processes. Parts of jobs spread over the other cores are behind a
  line each too (`smp::help`): a part that fails is given up and the job ends.
- **The watchdog.** Work behind `run_watched` (the apps' turns) is watched by the timer's
  interrupt on its core: 20 seconds without `guard::alive()` being called (the disk and USB
  layers call it, and a job spread over the cores counts) and it's abandoned from the
  interrupt, after the interrupt controller has been answered. Not while the heap's, the
  fonts' or the log's lock is held (by anyone): the work might be the holder, and a lock
  left held would stop everything later; it's tried again at the next tick.
- **What it doesn't cover.** The desktop's own code and the drivers still end in the crash
  screen. An app that fails while holding a shared lock can't be abandoned. Abandoned work
  isn't cleaned up. And there's no wall between apps' memory: one app can still scribble on
  another's. That last one is what separate address spaces buy: see the next section, where
  an app that has moved there gets all of it.

Tried in QEMU on both builds with boot option `failtest=panic|fault|hang:Calculator`: the
log says `guard: Calculator stopped: ...` (or `didn't answer for 20 seconds`), then
`desktop: Calculator was closed after failing`, and the desktop goes on. (The Calculator
has since become a program of its own, below; try `guard` with another app's name.)

## The app engine: apps that run separately, alongside (2026-12-09)

`user.rs`, `appabi.rs`, `arch/aarch64/user.rs`, and `apps/`. Theos is a hybrid: the kernel
is still one program (the drivers, the file systems, the desktop and the built-in apps
calling each other directly), and above it an engine runs apps that are programs of their
own. `guard` gives a built-in app somewhere to fail back to but can't promise it gets there;
an app on the engine can't reach anything to break, because the processor keeps it apart.
The Calculator, all six games, the Recording Studio, Experiments, Show me how, Mail, the
Camera, the Voice Recorder, the Clock, the Calendar, Notes, Contacts, Writer, PDF, the Text
Editor, Paint, Spreadsheets, Books, the Encyclopedia, Music, the Sound Editor, the Video
Editor, Photos, Photo Frame, Videos, the 3D Viewer and the 3D Editor run this way: every
app. Settings, Files, Disks, Import, Printers and Backup are the system's own tools and stay
in the kernel.

**What an app has.**

- *Its own address space.* Page tables of its own for the lower half of the address space
  with only its own memory in them: its program at 4 MiB (code that can't be written, data
  that can't be run), the memory it asks for from 256 MiB up (as much as its program is
  allowed: 64 MiB for the Calculator, 1 GiB for the games), a 1 MiB stack, a stack for each
  core's share of its spread-out work, each stack ending where nothing is mapped so running
  out of it is a fault like any other; and Theos's fonts, read-only (below). The kernel's
  half is there too, marked as the kernel's alone. On a PC that's a top-level table whose
  upper half is a copy of the kernel's; the kernel's half was given every top-level entry
  it will ever have at start (253 empty tables made, about 1 MiB), so the copy can never
  go out of date. On ARM it's TTBR0, which the kernel doesn't use for itself.
- *The lowest privilege.* Ring 3 on a PC, EL0 on ARM: no ports, no switching interrupts
  off, no halting. On every PC core the two fast call instructions (SYSCALL, SYSENTER) are
  switched off, so `int 0x80` is the only door; on every ARM core SCTLR_EL1.UMA is cleared
  so an app can't mask interrupts, and CNTKCTL_EL1 lets it read the counter (its clock,
  with no call).
- *Calls.* `appabi.rs` is the whole agreement, one file that is part of both sides:
  sixty-two calls (the next event, frames, hand over a picture, the look chosen in
  Settings, what a key types, clipboard, ticks, the date and time, pass a key back, sound
  room, sound, sound off, how the sound is doing and its clock, read a file, write a file,
  work on every core, a part done, more memory, the log, what it's doing, exit, a notice,
  open another app, point at something on the desktop, read aloud, Settings' text, the
  person's own files, the window's title, what's being read, what to open, ring, offer
  Undo, open a file in another app, start the photos full screen, and those that need a
  right, below) and seventeen
  events (the window's size, press
  with which button, drag, release, key down or up, the wheel with where the pointer is,
  frame, focus, the screen changed, a click, a hotkey, storage or a drive came or went,
  something to open, the window closed, Undo pressed, a media key, and one for trying it),
  each
  stamped with the tick it happened at, so a double-click is a double-click however busy
  the app was in between. The kernel never follows an address an app
  gives it: `Memory::pieces` looks it up in the app's own stretches of memory and uses the
  kernel's view of them, so a pointer into the kernel, or into nothing, is a refused call.
- *What its program may do*, written down with it (`Program`): its memory, the files in
  Theos storage's top folder it may read and write (the games: `Games.txt`, where the best
  scores have always been; the Calculator: none), the files of its own it keeps for each
  person, and its rights (below).

**Alongside, on the other cores.** An app's turn (from something happening in its window
until it waits for the next thing) is handed to a free core (`smp::spawn`), so a game
working out its picture never holds up the pointer, the sound or the desktop on the first
core; the desktop copies the app's last finished picture into its window whenever it draws.
A turn on another core goes on until the app waits; a core that's running an app keeps it
until it does, as with any work handed to a core. Only with one core does an app take its
turns on the first, a few milliseconds at a time (6 ms, then the timer's next tick); and
an app refused a core three ticks in a row (every other core busy, a video being decoded
on one) gets one such turn there rather than none. Calls that only the first core may
serve (storage) wait for it: the app's turn ends, and the desktop serves them at its next
tick (`Hosted::serve`), then gives the app its next turn.

Each core keeps what it needs for running apps (`Core`): on a PC, at the top of the stack
its processor switches to when something brings it out of ring 3 (its TSS's), where the
entry stubs find it with no lookup; on ARM, in a list by the core's MPIDR. `run` lets the
app go and returns like an ordinary function when it comes back: `enter` pushes the
registers a call keeps, notes the stack pointer in the core's `Core`, loads the app's
registers and does `iretq` / `eret`; whatever brings the processor back saves the app's
registers where they came from, takes the noted stack pointer and returns from `enter`.
So a call is served by ordinary kernel code on the ordinary kernel stack, with interrupts
on. The floating-point and vector registers are the app's own (FXSAVE on a PC; q0-q31,
FPCR and FPSR on ARM), and the kernel's settings are put back each time.

*Stopping one.* A turn on the first core is ended by its timer: on ARM directly; on a PC
(whose interrupt handlers only see where the app was) by sending the app on to a page of
the kernel's in its space that holds one instruction, `int 0x81`, which saves its
registers as a call does. An app that hasn't come back for an event for 20 seconds has
stopped answering; to stop it wherever it is, a PC sends the cores running its code an
interrupt of their own (`VEC_STOP`), and an ARM core sees the request at its own timer's
next tick (each ARM core has a timer, which only the first counts Theos's ticks by). A core
starts each turn and each part with old requests cleared, so a stop meant for one app can't
reach the next. Faults: every PC exception handler asks `user::fault` first, ARM's vectors
for "a lower level" go to `from_app`; if the fault was the app's, the turn ends saying
what it was (`it used memory that isn't its own (at 0x8, from its instruction at ...)`).

**All the cores for one app.** `PARALLEL` hands Theos a function and a count of parts; the
kernel spreads them over every core with its own `smp::run`, each part entering the app's
address space at its privilege on a stack of that core's own, coming back with
`PART_DONE` (a part may also ask for memory, log, or read the ticks; anything else stops
the app). A core stays in the app's memory for its whole share of the job and goes back to
its own when it has no more parts to take (`let_go`, from `smp::help`), not after each
part. The apps' library puts this under the names the kernel's code already uses
(`smp::run`, `math::par::run`), so the 3D core and the physics spread their work over the
cores in an app exactly as they do in the kernel.

**Drawing.** An app draws its picture itself, with the kernel's own drawing code built
into it (`gfx.rs`, `font.rs`, `raster.rs`, `math/`), at full speed in its own memory, and
hands it over finished (`PIXELS`: Theos copies it, so the app can start the next). The
fonts aren't copied into each app: the kernel shows its own pages of them (3.9 MB of
TrueType) to every app read-only at a fixed address, with a page listing where each is,
and `font.rs` built for an app (`theos_app` set) reads them there. The look chosen in
Settings (the highlight colour, bold text) comes with `LOOK` at start.

**Frames, input, sound, files.** An app asks for its next frame (`FRAMES`: one tick from
now while something moves, ten while nothing does) and is sent one when it's due if its
window is showing; asking again each time keeps a still game from waking the computer a
hundred times a second. It's told every key down and up, presses with which button,
drags, releases, the wheel, and when its window comes to the front or leaves it. A game
has the sound only while it's in front and nothing else (music, a video) is playing; an
app that plays things as Music does (the Voice Recorder playing back what it recorded) is
a player of its own, as Music and Videos are, and asks how the sound is
doing and where its clock is. Its sound goes through Settings > Sound's changes like
everyone's. Files: those its program lists, read and written whole through the first core;
with the files right, anything the person's files hold (below).

**The apps' side** (`apps/`). `apps/sdk` (`theos-app`) is the library: the calls, the start
and the panic handler (a panic says why and ends the app, from a part too), a heap behind
a lock (the kernel's `tlsf.rs` over memory asked for a megabyte or more at a time, with
room for the allocator's rounding up), `parallel`, the kernel's drawing, fonts and maths,
and stand-ins with the kernel's names for its clock, ticks, shared work, sound, keyboard
layouts and clipboard, so code written for the kernel builds unchanged. `build.rs` builds
`apps/` for the same kind of computer with a second `cargo` and the kernel takes the
programs in with `include_bytes!`: still one file to start, nothing to install.

- *The Calculator* (`apps/calculator`): its source as it was in the kernel. 186 KB on a
  PC, 235 KB on ARM, now with the kernel's drawing code in it.
- *The games* (`apps/games`): one program, started for one game in each game's window, so
  two games open are two programs that can't touch each other. `games/` is the games'
  source as it was in the kernel (moved from `src/games`), with the kernel's 3D core
  beside it; only the part that held all six together became one game a window
  (`games::Play`). The best scores stay in `Games.txt`: a game reads the file afresh and
  changes only its own line before writing it, so two games' windows don't undo each
  other. 669 KB on a PC, 604 KB on ARM, for all six with the 3D core and both physics
  engines.

**Tried** (QEMU: the PC build emulated, the ARM build under KVM on the Raspberry Pi 4 it's
developed on, 4 cores, 1024x768). Every game opened, drawn and played: Neon Grill (a ball
launched, 9,100 points), Mines (tiles opened), Sudoku (digits typed), Starbase Breach
(walked with the arrows), Solitaire and FreeCell (dealt). Neon Grill read its best score
from a seeded `Games.txt` through the first core ("High score 5") and, when the game was
over, wrote its new one (92,550) with the other games' lines left as they were. Boot option
`failtest=fault,kernel,forbidden,stack,nonsense,greedy,panic,hang,parthang,partfault:Mines`
made Mines go wrong ten ways in a row on ARM, six of them on the PC, opened again after
each: reading where nothing is, writing into the kernel, interrupts off, endless recursion,
a picture at a kernel address, memory without end, a panic, a loop that never ends (stopped
after 20 seconds on whatever core it was), a part of its spread-out work that never ends
(the same), and a part that faults. Each time only Mines closed, with the notice; Theos's
heap read the same after each closing as after the one before (19,014 KiB on ARM, 20,330 KiB
on the PC). The Calculator by mouse and keyboard on both.

**The Recording Studio** (`apps/studio`) moved too, and with it the engine learned what
only one program may do: `Program::rights`. The studio's are the screen (after each of the
desktop's turns that changed something, the changed parts of the main screen are copied
into a picture Theos keeps for it, with a map of what changed, and it's told with
`event::SCREEN`; `call::SCREEN` brings its own copy up to date with just those parts; the
windows, the pointer and clicks come with it), the sound coming in (the computer's own,
as `hda::tap_take` keeps it, and the microphones), the camera (Theos decodes its pictures),
hotkeys (Ctrl+Alt+R and Ctrl+Alt+P from anywhere start it hidden if it isn't running), and
saving big files into Videos > Recordings a piece at a time through the first core. Any
other program asking gets `NONE`. It tells the desktop it's busy or recording (`STATUS`),
so closing its window only hides it and its icon has the red dot. When it ends, however it
ends, the computer's sound, the microphone and the camera are let go (`user: let go of
...`). Its pictures are made and coded in its own turns, which the engine already runs off
the first core; the coder's bands go to every core through `PARALLEL`. Tried on ARM: 19
seconds at 1024 x 768 with the camera, 575 pictures (566 coded, 9 sent again while the coder
caught up, 5 ms each), the MP4 playing back cleanly in FFmpeg (H.264 and FLAC, 19.2 s);
Ctrl+Alt+R with the studio closed while the Calculator was being used, recorded and saved;
three ways to fail, each only closing it, Theos's heap the same after each. On the PC
build in the emulator it records and saves too (the emulated processor codes too slowly to
keep up, so most pictures are sent again, as before the move).

**The everyday tools** (`apps/tools`): Experiments, Show me how, Mail, the Camera and the
Voice Recorder, one program started for one of them in each window, as the games are.
Each is its source as it was inside the kernel (`lab.rs`, `guide.rs`, the 3D core and the
simulations from `src/`; Mail, the Camera and the Voice Recorder moved here), with what the
desktop used to do for it done through calls. With them the engine serves what an ordinary
app wants from the desktop:

- *The person's files* (`right::FILES`, `call::FS`). Lists, reads and writes in Theos
  storage, and reads of USB drives, phones and discs, all through the first core. Requests
  and answers are bytes in a little format of their own (`appabi::wire`: an operation, then
  numbers and names), and every folder or file the kernel shows the app is a number in a
  table it keeps for that app (where it is: Theos storage, or which drive and volume; and
  the file system's own entry). The app asks by number, so it never sees a disk address or
  a cluster, and a number the kernel didn't give it is refused. Big files are read and
  written a piece at a time (the 64 KB answer room grows when one doesn't fit). The kernel's
  `library::Storage`, `usb::Usb` and `fs::DirEntry` have stand-ins in the apps' library
  with the same names, so Mail's and the Recorder's code is unchanged.
- *What only the desktop can do*: keep a photo in Photos where Photos sees it at once
  (`SAVE_PHOTO`, the Camera), show a notice, open another app, point at an app's icon, the
  Applications button or the power button (the Guide's "Show me"), read aloud with Theos's
  voice, Settings' text, and a person's own files.
- *The first core woken*: a call only the first core may serve, made on another core, sends
  the first core an interrupt of its own (`VEC_WAKE` on a PC, software interrupt 1 on ARM),
  so it's served at once rather than at the timer's next tick.

The camera needs the camera right, the microphone the sound-coming-in right, and Mail,
the Camera and the Recorder the files right; Experiments and the Guide have none. Tried on
ARM: Ink in water stirred (49 ms a picture at 828 x 605 on 4 cores, 6 ms a step of the
water), a mailbox on a USB stick listed and a message read with the keyboard, a photo taken
of the pretend camera (boot option `testcamera`) kept in Photos > Camera and shown by Photos,
and three seconds recorded from QEMU's microphone, played back and kept as a FLAC file in
Music > Recordings (FFmpeg reads it: 4.0 s, 48 kHz).

**The document and reading apps** (`apps/docs`): Writer, PDF, the Text Editor, Paint,
Spreadsheets, Books and the Encyclopedia, one program started for one of them in each
window. Their source moved here as it was (the editors, the spreadsheet engine's screens,
the book reader, the ZIM reader); what the kernel still uses as well (the document formats
in `doc/`, PDF in `pdf/`, the shared document shell, spelling, text boxes, printing's paper
and layouts) stays in `src/` and is built into both. The engine learned what they need:

- *Printing* (`right::PRINT`): `PRINTERS` asks the desktop which printers there are (USB,
  the local network, the test printer), each by its kind and number; `PRINT_PAGE` hands
  over a page drawn at 100 pixels per inch, kept by the kernel (at most 500, none bigger
  than 4000 pixels a side); `PRINT` gives the desktop the job for that printer, which
  prints it exactly as before. The print dialogs are the apps' own, unchanged.
- *Opening from elsewhere*: Files, the search, the "carry on" cards and a phone's newest
  document send a file to the app that opens it (`docapps::app_for`, a list both sides
  build); the kernel gives the app a handle for the file and its folder, as for any file
  it lists, and tells it with `event::OPEN` (`TAKE_OPEN` brings the request). Books are
  sent by name, and the Encyclopedia words to look up.
- *The window's title* (`TITLE`: the document's name), *what's being read* (`RECENT`, for
  the "carry on" cards), *storage or a drive coming or going* (`event::CHANGED`: the lists
  are made again), *the sentence being read aloud* (`speak::NOW`, so the pages turn along)
  and whether reading came to its end (`speak::FINISHED`, kept for the app rather than lost
  to the next question), the books on the stick Theos started from (`wire::op::BOOT_LIST`,
  read through the same handles), where each book was left (`Books.txt`, the person's own,
  kept as the pages turn), and the words added to the spelling dictionary (`Dictionary.txt`,
  merged with another window's).
- *Pictures*: the apps' library now has Theos's own image decoders and codecs (`image.rs`,
  `imgfmt/`, `media/`, `video/`, built in as the drawing code is), so a picture in a
  document, a book or an article is decoded in the app, never in the kernel.

Tried on ARM (QEMU under KVM, 4 cores, 1024 x 768), each app opened as a program of its
own, with a library of a Word newsletter, an Excel budget, a CSV file, a text file, a PDF
made by ReportLab, a PNG, two EPUB books and a 77 MB Vikidia ZIM: the newsletter laid out
in Writer with its title in the window's bar; printed on the test printer (boot option
`testprinter=pcl`: the dialog listed it, both pages were handed over and a 393 KB PCL job
went out); the PDF drawn with its photo; text typed into the text file and saved through
the first core (40 bytes became 45); Paint and Spreadsheets opening theirs; the budget
double-clicked in Files and opened in Spreadsheets, charts and all; the shelf of books with
their covers, a book opened and its place kept in `Books.txt` as the pages turned; "cat"
looked up in the encyclopedia, its WebP photos decoded in the app. A double-click on a
document opened it ten times out of ten (before events carried their time it sometimes
didn't: the second click waited while the app drew the first). Boot option `failtest`'s
ten ways closed only Writer each time, Theos's heap the same after each (18,575 KiB). On the PC build
in the emulator: the newsletter, the text file typed into and saved, the shelf and "cat"
looked up, likewise.

**The Clock, the Calendar, Notes and Contacts** joined the everyday tools' program. The
desktop still reads their files itself, for what it does with the apps closed: the alarms
ring (`Clock.txt`), the calendar's reminders chime, today's events and birthdays show under
the clock, the search finds notes and people. When one of the apps saves a file, the kernel
notes it (`Hosted::take_written`) and the desktop reads its copy again; when the desktop
changes one itself (a one-time alarm that rang is off now) the app is told (`event::CHANGED`)
and reads it again. What else they needed:

- *Ringing* (`RING`): the Clock's timer, done, rings exactly as an alarm does, the desktop's
  reminder with its chime. While the timer runs the Clock says it's busy, so closing its
  window only puts it out of the way (as the Recording Studio's does while it records).
- *Undo* (`OFFER_UNDO`, `event::UNDO`): the notice along the bottom says what was deleted,
  with Undo beside it for ten seconds, as before; pressing it tells the app, which puts it
  back, saves, and says so.
- *A moment to keep things* (`event::CLOSE`): every separate app is now told when its window
  closes and has two seconds to keep what needs keeping and end; Notes saves what was typed
  a moment ago. An app's own files stay those of the person it started for, even if someone
  else has come to the computer meanwhile.
- *The wheel where the pointer is*, so Notes and Contacts scroll the list or the page under
  it; *the app's own item opened* (`ToOpen::Item`) for a note or a person the search found.

Tried on ARM: each opened as a program of its own with a library holding notes and
contacts (the Calendar showed a contact's birthday and the holidays, with the moon's
phases); a note typed and its window closed three tenths of a second later, the note in
`Notes.txt` afterwards; a contact deleted, the notice offering Undo, Undo pressed and the
contact back in `Contacts.vcf`; a one-minute timer started and the Clock closed ("The timer
is still going"), the desktop's reminder ringing "Timer done (1 minute)" a minute later.
The same on the PC build in the emulator. Twice in about a dozen runs on ARM a click in the
emulator didn't reach the app until the pointer moved again; three more runs of the same
steps didn't show it, and it isn't explained yet.

**Music, the Sound Editor and the Video Editor** (`apps/media`), one program started for one
of them in each window, their source moved out as it was; what the kernel still uses of
it (whether a file is a song or an album's cover, reading a song from wherever it is, the
files the boot loader loaded) moved into `movie.rs`, which both build. Music decodes and
plays in its own turns as Music's player; the Sound Editor finds its songs with a Music of
its own; the Video Editor reads its clips, draws its previews and codes its video in the
app, on every core. What the engine gained:

- *Keeping the computer awake* (`status::AWAKE`): while something plays, no screensaver
  and no sleeping when idle, as before for the built-in players.
- *Media keys* (`event::MEDIA`): play/pause, next, previous and stop go to Music (the play
  key opens it if it isn't open, and is kept for it until it has started); before the
  computer sleeps Music is told to pause.
- *A file opened in another app* (`OPEN_IN`): "Open in Sound Editor" in Music hands the
  kernel the song's handle; the kernel looks it up in Music's table and gives the Sound
  Editor a handle of its own for the same file (`ToOpen::Shown`).
- The playlists are each person's own (`Playlists.txt`); the Video Editor making a video is
  busy, so closing its window only puts it out of the way until the video is saved.

A fault found on the way: the kernel's table of files an app is writing a piece at a time
was emptied at every tick (it was meant to be emptied only when the app had ended), so
nothing big could be saved piecewise. Fixed. Tried on ARM with a library holding two photos
and a song: Music listed it with its tags and played it to the end (the emulator's sound
card took all twelve seconds of it); "Open in Sound Editor" opened it there, decoded, 12 s;
the Video Editor showed its photos, took one into a movie and, its window closed while it
worked, saved `My movie.mp4` (854 x 480, five seconds, H.264; FFmpeg decodes it without an
error). On the PC build in the emulator the song played and opened in the Sound Editor; the
export began, but the emulated processor codes too slowly to finish it in two minutes.

**Photos and Photo Frame.** Photos joined the media program (its source, the photo editor
and its print dialog moved out; what the kernel still uses, where a file's bytes come from,
stayed in a small `photos.rs`); Photo Frame the everyday tools'. Photos lists the library
itself, decodes its thumbnails and photos in its own turns on every core, keeps the
favourites (each person's), the albums and when photos were taken, and saves an edit
itself: the editor's steps and the JPEG and PNG coders are in the app. From the kernel it
needed:

- *The photo-safe ways of changing files*, as file operations: whether a copy of the
  original is kept, replacing a photo by an edited one with the original kept in
  `Originals`, saving an edited copy beside it, putting the original back, and the Recycle
  bin and back again (Undo on the notice, as before).
- *What only the desktop does with a photo*: as the desktop's background or the person's
  picture (`SET_WALLPAPER`, `SET_PICTURE`: the kernel reads the file by the app's handle),
  printing photos at the printer's own resolution as it always has (`PRINT_PHOTOS`, the
  print right), and the photos the boot loader loaded with Theos, which Photos shows when
  there's no Theos storage (`LOADED_PHOTOS`, read like any file).
- *Being opened on a set of photos* (from Import, Files, the search: `ToOpen::Photos`), and
  the pointer's moves over its window with no button held (`event::MOVE` with `c` 0) for the
  editor's brush.
- Photo Frame changes four of Settings' choices (the screensaver, its wait, how long each
  photo stays, mixed up or in order): `CHANGE_SETTINGS`, refused for any key its program
  doesn't list (`Program::settings`); `SLIDESHOW` starts the photos.

The apps' library now paints a window's inside before the app draws, as the desktop always
has for its own apps (Photos leaves parts of it alone). Tried on ARM with a library of two
photos: Photos listed and decoded them (four cores, 330 ms), showed one, opened from Files
on the photo double-clicked ("1 of 2" in its folder), made it the desktop picture, and its
editor's Auto, saved as "Replace original", left the edited photo in place and the original
in `Originals`. Photo Frame showed Settings' choices and the library's photo count, changed
two of them (`Settings.txt` saved them) and started the photos full screen. On the PC build in
the emulator Photos listed, decoded and showed the photos too.

**Videos** joined the media program too (`videos.rs` moved out as it was; `movie.rs` keeps
which files are videos, for Files and the search). It lists the videos itself, reads and
decodes them in its own turns, plays their sound as Videos' player and keeps each person's
places (`Videos.txt`). What stayed in the kernel is what needs the display engine or the
graphics chip, offered as calls:

- *The picture shown by Theos* (`VIDEO_FRAME`): the app hands over each decoded picture
  (its YUV planes, and where it goes in the window) and paints that place in the overlay's
  key colour. On an Intel chip whose overlay plane works, the display engine converts and
  enlarges it there, as it did for the built-in player; anywhere else Theos converts it on
  every core (`videoplane.rs`), keeps it for redraws and puts it only where the key colour
  is left, so the name and the controls drawn over it stay on top. When only the picture
  changed, only the Videos window is drawn again and sent, as before. `VIDEO_OFF` when there
  isn't one any more (a rotated video, or one Theos can't take, is drawn by the app).
- *Full screen* (`FULLSCREEN`): the window takes the main screen, and the pointer, the
  wheel and the keys go to it there.
- *H.264 through the graphics chip's video engine* (`H264`: opened with the stream's
  parameter sets, packets in, pictures out in display order), where Theos has the Ivy
  Bridge engine; the engine is still checked against Theos's own decoder for each video's
  first 48 pictures. Elsewhere the app decodes it itself, as the built-in player did.
- The play key plays and pauses it, it's told to pause before the computer sleeps, and the
  computer stays awake while it plays, as with Music.

Files now opens a video in Videos and a song in Music with a double-click (it said it
couldn't open them). Tried on ARM with a library of three videos (H.264 854 x 480 with FLAC
sound, a minute of H.264 with AAC, the Theora and Vorbis Steamboat Willie clip): Videos
listed them with their first pictures and lengths and played each with its sound, went
full screen and back, kept the minute-long one's place (0:21) and carried on from it after
the computer was started again, and opened the clip double-clicked in Files. In its window
the clip was drawn 260 times in 10 seconds, 172 of them just the video, 8 ms drawing and
2 ms sending each.

**The 3D Viewer and the 3D Editor** (`apps/models`), one program started for one of them
in each window, their source moved out as it was (the kernel's `g3d` built in). Each draws
its 3D on every core in its own memory, ray traces there, reads and saves its models
through the file service. What they needed:

- *The render engine* (`RENDER3D`): where Theos uses the Intel chip's render engine, the
  Viewer works out each corner as before, on all its cores, and hands Theos the corners,
  the triangles, the model's colour or checks and its picture; Theos checks every number
  (sizes, nine floats a corner, every triangle's corners among them, so the engine can't be
  pointed outside what it was given), keeps the engine's memory for that app while the size
  stays the same, has the engine draw the model and its highlights over the picture and
  copies the result back. If it can't, the Viewer draws the model itself, as before.
- *Every move and button as they are* (`event::MOUSE`, asked for with `status::MOUSE`):
  the Editor works as Blender does, with the middle button, with the pointer moving while
  no button is held, and with G, R and S carrying things along until a click
  (`status::CAPTURED`: every move goes to it, wherever the pointer is, as while a button is
  held). The desktop sends them only to an app that asks.
- *Edit*: the Viewer hands its model to the Editor as Music hands a song to the Sound
  Editor (`OPEN_IN`), and its solids by number (no file: `ToOpen::Item`).
- When the Editor saves a model or a picture, the apps showing the library look again, as
  before (the file service notes a save in Theos storage); the Viewer keeps the model it
  was showing chosen.
- How much memory it may still have (`GROW` with 0): the ray traced pictures are as big as
  that allows, as they were as big as Theos's heap allowed.

Tried on ARM with a library holding an STL vase and an OBJ house: the Viewer turned its
ring (9,216 triangles at 589 x 510 in 25 ms a picture on four cores) and the vase (11,616
triangles, 36 ms), turned it by dragging and ray traced it (4 samples, 2.1 million rays a
second); its Edit opened the Editor with the vase; G moved it with the pointer and a click
put it down; a drag turned the view; Rendered traced 2.7 million rays a second; Save wrote `Models/Vase.obj` and the Viewer's list showed it at
once.

**What it costs.** Neon Grill on ARM: 24 ms a picture at 692x655 on 4 cores, against 18 ms
built in, and 1,363 µs of physics a 10 ms tick (290 bodies). The difference is the cores'
switching into and out of the app's memory for each spread-out job (a fresh TLB each time)
and the picture copied once more on its way to the screen. An app that's idle costs
nothing: it's waiting in a call and has no turns; a game that's still asks for ten frames a
second.

**Not done.** Videos' picture on the overlay plane, its H.264 through the video engine and
the 3D Viewer's models through the render engine, since the move, can only be tried on an
Intel chip. A document app closed with changes not saved still loses them, as
it did built in: it's told its window closed, but there's no window left to ask "Save
changes?" in. Settings, Files, Disks, Import, Printers and Backup stay in the kernel by
design: they are the system's own tools, working on the drives, the network and the other
apps' files. Nothing lets an app be more than one window, or load a program from a drive. On real hardware it's untried
on both kinds of computer: the lines to look for are `user: <app> started` and `user: <app>
closed: ... ms in all, ... ms of it Theos answering its calls`.


# 64-bit ARM and the Raspberry Pi 4 (2026-12-01)

Theos builds for 64-bit ARM too (`cargo build --release --target aarch64-unknown-none`: Rust's
own bare-metal target, NEON on, strictly aligned accesses), first for the Raspberry Pi 4 started
by its UEFI firmware ([github.com/pftf/RPi4](https://github.com/pftf/RPi4)), then Limine. The
user's guide is [raspberry-pi.md](raspberry-pi.md). What's different from a PC lives in
`src/arch/aarch64/`; everything else is shared.

## Stages

1. **Building** (`build.rs`, `linker-aarch64.ld`, `src/port.rs`, `src/mmio.rs`): the linker
   script follows the target; `Cargo.toml` takes the `x86_64` crate only for PCs; I/O ports
   (which ARM doesn't have) read as all ones and ignore writes, so drivers for PC-only chips
   find nothing; the processor-specific pieces (`interrupts`, `cpu`, `smp`, `sleep`, `mmio`)
   come from `src/arch/aarch64/` instead; reading the time-stamp counter, cache-line flushes
   and memory fences became `cpu::timestamp`, `flush_line`, `write_fence`, `full_fence` and
   `dma_fence` on both. The firmware's ACPI code (`aml.rs`) saves and restores x19-x30, the
   stack and d8-d15 around a call instead of the PC's registers.
2. **Starting** (`main.rs`): the floating-point unit on (CPACR_EL1.FPEN) before any compiled
   code, and the stack moved to SP_EL1: Limine starts the kernel on SP_EL0, and the first
   interrupt switched to a stale firmware stack (found from QEMU's `-d int` log: a data abort
   at the stack, then the same vector over and over).
3. **The firmware's tables** (`arch/aarch64/firmware.rs`): Limine's direct map on ARM leaves
   out the firmware's own memory, where the ACPI tables are (a translation fault at the RSDP),
   so tables are mapped as needed. The MADT gives the GIC (distributor and CPU interface,
   version 2) and the cores, the MCFG memory-mapped PCI configuration space, the SPCR the serial
   port (an ARM PL011, or the Pi's mini UART), the FADT whether PSCI goes through HVC or SMC.
   The log kept in memory until then goes out on the serial port once it's found.
4. **Interrupts and the timer** (`arch/aarch64/interrupts.rs`): Theos's vector table (VBAR_EL1;
   every exception saves all registers, the vector registers too), the GIC-400's distributor and
   CPU interface, the virtual timer (PPI 27) at 100 Hz, `wfi` for idling. Synchronous
   exceptions end in the crash screen with the exception syndrome decoded.
5. **Memory types** (`arch/aarch64/mmio.rs`): device registers and video memory are mapped into
   a window of their own (0xFFFF_C000_0000_0000) by walking and extending the page tables
   Limine made (TTBR1). Limine's MAIR has write-back memory in its first two slots and device
   memory in the rest, nothing "normal, not cached": slot 7 gets that (0x44) on every core.
6. **The cores** (`arch/aarch64/smp.rs`): Limine starts them (PSCI); each gets the floating-point
   unit, the MAIR, its vector table and timer. Waiting cores sleep with `ldaxr` and `wfe`, the
   ARM way of watching a memory word (the PC's MONITOR/MWAIT). All 4 work in QEMU. Only
   that is ARM's own: jobs and tasks are handed out by the same code as on the PC (`smp.rs`,
   one copy since 2026-12-09; before, each kind of processor had its own copy of it). A core
   that just had work waits a tenth of a millisecond for more before it sleeps: work comes
   in bursts (a video picture's rows of tiles, one after another), and on a PC going into a
   deep sleep and out again between two of them costs more than the wait.
7. **The clock** (`rtc.rs`): no CMOS clock on ARM, and the Pi 4 has no clock at all. Limine's
   date-at-boot (from UEFI's GetTime) plus the counter (CNTVCT, 54 MHz on the Pi); setting the
   time lasts until the computer is turned off.
8. **Turning off and restarting** (`power.rs`): PSCI SYSTEM_OFF and SYSTEM_RESET.
9. **USB on the Pi 4** (`pci.rs`): its VL805 xHCI controller is on the Broadcom (BCM2711) PCI
   Express lane, whose configuration space isn't ECAM: the root port's is at the start of the
   controller's registers (0xFD500000), bus 1's through a window at +0x8000 that an index
   register at +0x9000 points at the device (as Linux's `pcie-brcmstb`). In its default "ACPI +
   XHCI" mode the firmware describes the controller only as an ACPI device (`XHC0`, in a table
   named `RPI4XHCI`); Theos recognises that table (or `RPI4PCIE`) and scans the bus itself. The
   memory window is at 0x6_0000_0000 for the processor and 0xF8000000 for PCI, so BARs are
   moved by the difference. DMA addresses are the physical ones (the inbound window maps the
   first 3 GB as they are, and the firmware limits memory to 3 GB). The xHCI driver already used
   only 32-bit register accesses, which the VL805 needs.
10. **Caches** (`memory.rs`): the Pi 4's PCI Express isn't cache-coherent (`_CCA` 0), nor is the
    display. There every DMA buffer gets an uncached view, which drivers use (the buffer's
    cache lines are written back and dropped first; buffers take whole 64-byte lines so nothing
    else shares one), and the screen is drawn through an uncached view of the framebuffer.
    The xHCI rings' and doorbell's fences became `dsb sy` (system-wide). Boot option
    `uncacheddma` does the same in QEMU; it only works under TCG (`./test.sh --arm --tcg`):
    with KVM, QEMU's devices read guest memory through the host's caches and see stale data.
11. **The Pi image** (`tools/make-usb.sh --pi`, `mkimg piimg`): the PC stick's layout (GPT, a
    192 MiB FAT32 boot partition since 2026-12-11, 128 before) with the Pi firmware at its top and a hybrid MBR: entry 1 is
    the boot partition as type 0xEF, which the Pi's boot ROM looks for; entry 2 is 0xEE from
    block 1, so UEFI and Theos read the GPT. Theos adds its storage partition to the GPT
    without touching the MBR, so the Pi still starts afterwards. Self-update (`update.rs`)
    checks the kernel file's ELF machine, so a PC stick never updates a Pi or the other way;
    `tools/update-stick.sh` does the same.

Checked in QEMU's ARM machine (`virt`, AAVMF, KVM on the Pi 4 this was written on, and TCG):
the desktop and apps, four cores, USB keyboard, mouse and drives through xHCI over ECAM,
turning off, the Pi image started from a USB stick and making its storage partition, and the
uncached DMA path (TCG). **Not yet tried on a real Pi 4**: the BCM2711 configuration access,
the VL805, the uncached views, the PL011, the firmware's real tables. Limine in QEMU's ARM
UEFI crashes (a synchronous exception before its menu) when started from a USB drive backed by
QEMU's virtual FAT folder (`fat:rw:`), but not from a real image on the same USB drive, so the
development boot folder goes on a virtio disk instead.
