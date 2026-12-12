# Running Theos on a real PC

This guide covers making a Theos USB stick, booting a PC from it, and what to report back.
Theos runs entirely from the stick. It doesn't change the PC's internal disk unless you
explicitly choose **Set up Theos storage** in Import.

## 1. Get the files

The quickest way: download them from the
[latest release](https://github.com/PadenJohnson/Theos/releases/tag/latest)
(`theos.img.xz`, compressed to about 37 MB; Rufus and Etcher write it as it is, no unpacking
needed; or `theos-usb.zip` for option B below). It's rebuilt and boot-tested every time new
work is pushed.

Or build them yourself in the project folder, on Windows:

```powershell
powershell -ExecutionPolicy Bypass -File .\tools\make-usb.ps1
```

or on Linux (including a Raspberry Pi; needs a C compiler besides Rust):

```bash
tools/make-usb.sh
```

This creates:

| Output | Use it for |
|---|---|
| `dist\theos.img` (195 MB) | **Recommended.** Written to a stick with Rufus or balenaEtcher. Boots on UEFI *and* old BIOS PCs, and keeps your photo library on the stick. |
| `dist\theos-usb\` | Files to copy onto a FAT32 stick. UEFI PCs only, no library on the stick. |

## 2. Make the stick

Use a stick you don't need: **writing the image erases it.** Any size works; 8 GB or more
leaves plenty of room for photos.

**Option A, disk image (recommended)**

1. Download [Rufus](https://rufus.ie) (Windows) or [balenaEtcher](https://etcher.balena.io).
2. Rufus: pick the stick under *Device*, click *SELECT* and choose `dist\theos.img`, click
   *START*. If it asks, choose **DD Image mode**. Etcher: *Flash from file* → `theos.img`
   (or the downloaded `theos.img.xz`) → select the stick → *Flash*.
3. Windows may say the stick needs formatting afterwards. **Click Cancel.** That's normal,
   because Windows can't read Theos's library partition.

**Option B, copy files**

1. Format the stick as **FAT32** (File Explorer → right-click the stick → *Format*). Windows
   only offers FAT32 for sticks up to 32 GB.
2. Copy the *contents* of `dist\theos-usb\` (the `EFI` and `boot` folders) to the stick, or
   let the script do it: `.\tools\make-usb.ps1 -CopyTo E:` (use your stick's letter; it
   refuses anything that isn't a removable FAT32 drive, and never formats).

## 3. Boot the PC from the stick

1. **Secure Boot can stay on.** (If the PC refuses the stick outright, look in the firmware
   setup for *Allow Microsoft 3rd Party UEFI CA* and turn it on; some Lenovo and Surface
   PCs have it off.)
2. Plug in the stick, power on, and press the **boot menu key** right away:

   | Brand | Boot menu key |
   |---|---|
   | Dell | F12 |
   | HP | F9 (or Esc, then F9) |
   | Lenovo | F12 (laptops: Fn+F12, or the small Novo button) |
   | ASUS | F8 (laptops: Esc) |
   | Acer | F12 (enable "F12 Boot Menu" in setup first) |
   | MSI | F11 |
   | Gigabyte | F12 |
   | ASRock | F11 |

3. Pick the entry that starts with **UEFI:** followed by your stick's name.

Theos's desktop should appear within a few seconds.

### The first time with Secure Boot on (once per PC)

Theos starts through *shim*, the Microsoft-signed starter Linux uses. The first time, shim
doesn't know Theos yet and asks you to approve it:

1. A blue box says **Verification failed: (0x1A) Security Violation**. Press **Enter**.
2. "Shim UEFI key management" counts down: press any key.
3. Choose **Enroll hash from disk** (with the arrow keys and Enter).
4. Choose the stick (**THEOSBOOT**), then **THEOS-SECURE-BOOT.efi**. (On a stick made
   before Theos was renamed in December 2026: **SOLONBOOT** and **SOLON-SECURE-BOOT.efi**.)
5. Choose **Continue**, then **Yes**, then **Reboot**.

After that, Theos starts with no questions, from the stick or after installing it. Theos's
boot loader then checks that Theos itself is signed by its makers, so a new version of Theos
needs no new approval; only a new boot loader does, which the release notes will say. (A
stick made before December 2026 has Limine as its boot loader: writing the new image onto it
means approving once more.) With Secure Boot off, none of this appears.

## 4. What to expect

- **First boot from the image (Option A):** Theos automatically sets up a "Theos Library"
  partition in the rest of the stick. Photos you import, and edited photos, are kept there
  and travel with the stick. Import shows it under *This computer → Theos storage*.
  Then, in the background, Theos puts the **Family Pack** that comes with it into that
  storage (about 1 GB: a note says when it starts and when it's done, a few minutes on a
  USB 3 stick): photos in Photos, cartoons and films in Videos, songs in Music and picture
  books in Books, to keep or delete like your own. Use a stick of 4 GB or more.
- **Option B sticks** have no library; you can view photos from other drives but not
  import or save edits, unless the PC has free internal disk space for *Set up Theos storage*.
- **Other USB drives and SD card readers are only written to when you ask.** Files can add
  copies to them (it never changes or deletes what is already there), and Disks can erase one
  after two warnings. Theos never erases an internal disk or its own stick.
- **Internal disks** (NVMe/SATA) are detected but not touched unless you confirm *Set up
  Theos storage*, which only ever uses empty space.
- To go back to Windows: shut down, remove the stick, and turn the PC on.

## 5. Known limits on real hardware

- **Laptop touchpads** on I2C (most laptops since about 2016) are new and not yet tried on a
  real laptop; if yours doesn't move the pointer, plug in a USB mouse. Laptop keyboards
  usually work. Older laptops' ALPS and Synaptics PS/2 touchpads scroll with two fingers (new);
  any other works as a mouse.
- **A second monitor on Intel graphics** is lit on Sandy and Ivy Bridge laptops (HDMI, VGA, a
  dock's DVI); VGA works on a Latitude E6530. If it stays dark, F12 then S saves the log
  (lines starting `intel:`) to the stick. On laptops that also have an NVIDIA chip, the HDMI
  and DisplayPort sockets may be wired to that chip, which Theos can't light yet (the log's
  `nvidia:` lines say which sockets are its): use VGA there for now.
- **Very high-resolution screens** (4K): choose Large or Extra large text in Settings.
- **Built-in SD card slots** work when they're the standard kind (most laptops); Realtek's
  own card readers (many laptops since about 2014) don't yet: use a USB card reader there.
- **No Wi-Fi or networking**: that's by design.
- **Sound** works with Intel High Definition Audio, the sound chip in nearly every PC since
  about 2005. Sound over HDMI to a TV isn't supported yet. If the Video Editor says
  "(no sound card)", F12 shows what Theos found (lines starting with `hda:`).
- **Videos**: phone videos in H.264 (most Android phones, and iPhones set to "Most
  Compatible") and camera .avi videos play in Videos and work in the Video Editor. iPhone
  videos in HEVC ("High Efficiency", the iPhone default) can't be played yet. Big 1080p and 4K
  videos may play jerkily on slower PCs: Theos decodes them on one processor core.
- Exported movies (in the Videos folder) are MP4 with H.264 picture and FLAC sound. They
  play in Windows' own player (checked). Most recent phones and web browsers handle FLAC
  sound in MP4 too, but some players and TVs may show the picture without sound.

## 6. Reporting how it went

- **F12** shows Theos's diagnostics: the boot log, including which USB devices, disks and
  screen size were found. Take a photo of it, or press S there to save it on the stick as
  `THEOSLOG.TXT`. Turning Theos off or restarting it from its menu also leaves the session's
  log on the stick, as `LASTLOG.TXT`.
- If Theos hits a problem it shows a **red "Theos stopped" screen** with details. Take a
  photo of that too.
- If nothing appears after choosing the stick, note the last thing on screen (a black
  screen, a "Theos couldn't start" message, or the PC returning to its boot menu) and the PC's
  make and model.
- If the laptop doesn't wake from **deep sleep** and has to be switched off with the power
  button, note which keyboard lights (Caps Lock, Num Lock, Scroll Lock) were on, and whether
  the power light was pulsing (asleep) or steady: Theos lights them as it goes (Scroll Lock
  alone: it got stuck getting ready, before sleeping; none: it slept, but the processor
  never came back to Theos; Caps: Theos's code runs again; Caps + Num: the firmware's wake-up
  method finished; all three: the devices are set up again, only the screen is left). Theos saved its log as `SLEEPLOG.TXT` on the stick just
  before sleeping, and the next time it starts it switches to light sleep by itself.

To check the crash screen itself, add the line `    cmdline: crashtest` to the end of
`boot\theos.conf` on the stick (`boot\limine.conf` on a stick made before December 2026):
Theos will show the red screen two seconds after starting.
Remove the line afterwards.

## Phones

Plug the phone into the PC with its charging cable (a cable that only charges won't work).

- **Android:** unlock the phone, pull down the notification "Charging this device via USB",
  tap it and choose **File transfer** (sometimes called MTP). The phone then appears in Files
  and Import. If Theos shows "Unlock the phone..." first, do that and click the phone's row in
  Import.
- **iPhone:** unlock it and tap **Trust** (or **Allow**) when it asks about this computer.
  Theos sees the photos and videos in the camera roll (Apple doesn't let other computers see
  other files). If the iPhone is set to save photos as HEIC, keep *Settings > Photos >
  Transfer to Mac or PC* on **Automatic** so it sends ordinary JPEG photos.
- **Cameras:** turn the camera on; some need a "PC connection" or "MTP/PTP" USB setting.

In Import, open the phone and press **Import new photos & videos**: everything that wasn't
imported before is copied into Theos storage (a folder named with today's date and the phone).
Pressing it again later only copies the new ones. Theos never changes or deletes anything on
the phone.

## Installing on the computer's disk

Once Theos works well from the stick, it can live on the computer's own disk instead:

1. Start the PC from the Theos stick.
2. Open **Disks** and press **Install Theos here** on the internal disk. (Theos also offers
   this once at startup.)
3. Read the two warnings: **everything on that disk is erased** (Windows, programs, files).
   Copy anything you want to keep onto a USB drive first.
4. Theos copies itself and everything in its storage on the stick (photos, documents,
   settings) to the disk. Then remove the stick and press **Restart now**.

If the PC still starts the old system or the stick, open its boot menu at power-on (often
F12, F9, F8 or Esc) and pick the internal disk, or put it first in the firmware's boot order.
Disks with 4K sectors aren't supported by the installer yet.

## Updating an installed Theos

No reinstall needed: download the [latest release](https://github.com/PadenJohnson/Theos/releases/tag/latest)
or build the new version, then either write `dist\theos.img` to a
USB stick, or copy the `dist\theos-usb` folder's contents (the `boot` folder is what matters)
onto any FAT32 or exFAT USB drive. On the installed PC, plug it in, open **Disks** and press
**Update from USB** on the internal disk. Theos shows both versions (with their dates) and
whether the USB one is newer, then replaces only the system; photos, documents and settings
stay. Restart to use the new version. (A new version that changes the bootloader itself
would need a reinstall; normal updates don't.)

## If the install button is missing

The **Install Theos here** button only appears when Theos can see the USB stick it started
from. If Disks says it "started from a USB stick it can't reach", try another USB port
(a blue USB 3 port is best), restart, and check again. If no port works, press **F12** and take
a picture of the screen.
