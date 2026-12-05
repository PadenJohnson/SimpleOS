# Storage and USB still to come

What SimpleOS could still do with disks, drives and USB, judged by what it's for: an
offline family computer that has to get along with whatever drives and gadgets a household
already has. Each says whether it's worth doing, what it would be, and what it needs. The
first four of the list made in December 2026 are done (below); these are the rest, roughly in
the order they're worth doing.

## Done (2026-12-04)

- **Card readers with several slots**, and cards put in and taken out while Solon runs.
- **Deleted photos and videos found** on cards and USB sticks (Disks > Find deleted photos).
- **Linux (ext2/3/4) and Mac (HFS+) drives** read, Time Machine backups' folders included.
- **BitLocker drives** unlocked with their recovery key, password or startup key file.

Then what those left undone:

- **Copies added to Linux and Mac drives** (Files' Copy to and Backup), and to cards in USB
  card readers.
- **Deleted photos stored in pieces**, and **cameras' raw photos** (CR2, CR3, NEF, ARW, ORF,
  RW2, RAF, PEF, DNG), found.
- **Deleted photos on Windows (NTFS) drives**, found from the drive's file table.
- **BitLocker with the PC's security chip (TPM)**: explained instead of done, because it
  can't be: the chip opens the drive only for that PC's own Windows, and that's the point.
  Solon asks for the recovery key and says why.

And from the list below (2026-12-05):

- **A USB stick or card checked for being as big as it says** (Disks > Check real size), and a
  fake one set up at its real size. Done by trying a few hundred places in the drive's empty
  space rather than filling it: about a minute instead of hours, and nothing on the drive
  changes. Still open: a fake with a memory of recent writes bigger than the few megabytes
  the check writes would pass (only filling the drive finds that), and drives that aren't FAT
  or exFAT have to be erased first.
- **Deleted photos on Windows (NTFS) drives found by searching the empty space** too, after
  the file table: photos whose record in the table has been reused by newer files come back
  (without their names), as on a formatted card.

See features.md and hardware.md for what each does and how it was checked.

## Next: worth it, and not too big

| What | Worth it? | What it would be | What it needs |
|---|---|---|---|
| **Writing to Windows (NTFS) drives** | Yes, the most asked-for: most external drives sold are NTFS, and Backup and "Copy to USB" can't use them. | Add files and folders to an NTFS drive (never change or delete what's there, as with USB drives now). | Large, and the most care: new MFT records, the bitmap, folder indexes (B+ trees that split), the $LogFile left consistent. Must refuse a drive Windows left "hibernated" (Fast Startup) or marked dirty, as Linux's ntfs3 does. Checked against `ntfsfix`/`chkdsk` results and Linux's driver. |
| **Solon storage on two disks (a mirror)** | Yes, on desktops with two disks: a dead disk loses nothing. | "Keep a second copy on <disk>" in Disks; Solon writes to both; if one dies, Solon goes on with the other and says so; a new disk is copied onto in the background. | Medium: `raid.rs` already reads and writes mirrors. A Linux md 1.0 superblock at the end of each partition (each disk alone is still a plain exFAT volume, and Linux can assemble it), rebuild with a recovery offset, the dirty mark as for Intel's. |
| **TRIM for SSDs** | Yes, but nobody sees it: SSDs stay fast and last longer. | Tell an internal SSD which blocks Solon storage freed (deletes, the Recycle bin emptied). | Small: ATA DATA SET MANAGEMENT (AHCI) and NVMe Deallocate, from exFAT's freed clusters, in batches when idle. |
| **Wiping disks before giving a PC away** | Yes: people worry about their files on an old PC. | "Erase this disk securely" in Disks (internal disks too, after two confirmations): the disk's own secure erase. | Small to medium: ATA SECURITY ERASE UNIT (the "frozen" state many firmwares set needs a sleep and wake first), NVMe Format with Secure Erase or Sanitize. Never Solon's own disk while it runs from it. |

## Then: a little more work

| What | Worth it? | What it would be | What it needs |
|---|---|---|---|
| **Copying onto phones** | Yes: putting music and photos on an Android phone. | "Copy to phone" in Files, Music and Photos. | Medium: MTP SendObjectInfo/SendObject (Solon reads phones already); iPhones accept photos only through PTP's ObjectSend on some models. |
| **USB headsets on older PCs** | Somewhat: PCs from before about 2012 have only USB 2 ports. | USB sound out on EHCI (and USB 1 controllers), not only on USB 3 ports. | Medium: isochronous OUT transfers on EHCI (iTDs; cameras already use isochronous IN there), and split transactions (siTDs) for full-speed headsets behind a USB 2 hub or root port's transaction translator. |
| **Faster external SSDs (UASP)** | Somewhat: twice the speed for a fast USB 3 SSD; sticks and hard disks gain little. | USB Attached SCSI where a drive offers it. | Medium: xHCI bulk streams (UAS on USB 3 uses four endpoints with stream IDs), the UAS command/status IUs; Bulk-Only stays for the rest. |
| **USB floppy drives** | Somewhat, and it fits SimpleOS: old documents and photos on floppies. | A USB floppy drive works like a USB stick (FAT12, which Solon reads). | Small to medium: the UFI command set over CBI transport (control endpoint + interrupt status), 2,880-sector disks, a disk put in and taken out. |
| **Copying an old disk to a new one** | Somewhat: moving to a new SSD. | "Copy this disk to..." in Disks: everything, partitions grown to fill a bigger disk. | Medium: block copy with progress; GPT's backup header moved to the new end; the last partition grown (NTFS needs its own resize). |

## The readers made in December: what they still leave out

| What | Worth it? | What it needs |
|---|---|---|
| **Apple's APFS** (Macs since 2017, Time Machine since Big Sur) | Yes, but big. | Container superblock, object maps (B-trees of B-trees), snapshots, file extents; encrypted volumes need the user's password. |
| **btrfs and LVM** (Synology and other NAS boxes, Fedora) | Somewhat: a NAS's disks moved to a PC. | LVM's text metadata and linear/striped logical volumes (small); btrfs's chunk tree, subvolumes and compression (large). Synology's "SHR" is Linux RAID + LVM, both of which Solon then reads. |
| **Classic HFS** ("Mac OS Standard", Macs before 1998, Mac floppies) | Somewhat, and it fits SimpleOS. | 512-byte B-tree nodes, 31-character Mac Roman names, extents of 16-bit blocks: smaller than HFS+. |
| **HFS+ compressed files** | A little: mostly macOS's own app files. | decmpfs: the zlib kinds (inline in the attribute, or in the resource fork in chunks); LZVN/LZFSE are bigger. |
| **ext4's journal** | A little: only after a power cut on Linux. | Replay the journal's committed transactions in memory before reading. |
| **BitLocker being converted, "encrypt on write"** | A little. | The conversion's boundary from the metadata (encrypted below, not above); cryptsetup doesn't open these either. |
| **Linux RAID written to; AMD RAIDXpert; Storage Spaces** | Little to some. | md writes need its write-intent bitmap kept; AMD's format isn't published; Windows Storage Spaces' is only partly worked out by others. |
| **Photo search: files in pieces on a formatted card** | Some, for photographers. | With no folder entry left there's nothing saying where a file's next piece is: JPEGs would need their picture data decoded as it's followed, to tell where a piece stops making sense (as PhotoRec does), videos their boxes. |
| **Linux and Mac drives: what Solon doesn't write** | A little. | A file that needs more than eight pieces on a Mac drive (its extents-overflow tree); a third index level in a huge Linux folder ("largedir", over about 50,000 files on 4 KiB blocks); drives with 64 KiB blocks; Linux drives with quotas or bigalloc. Each is refused cleanly now. |
| **BitLocker written to** | A little. | Encrypting on the way out (AES-XTS the same way as reading; AES-CBC with the diffuser run forwards), then NTFS writing (above). |

## Left out on purpose

- **Network storage and cloud drives** (a NAS over the network, OneDrive, Google Drive):
  SimpleOS is offline by design.
- **USB network adapters and tethering**: the same.
- **Opening BitLocker with the PC's security chip (TPM)**: by design the chip gives the key
  only to that PC's own Windows, started its usual way; that's what keeps a stolen laptop's
  disk closed. The recovery key is the way in for anything else.
